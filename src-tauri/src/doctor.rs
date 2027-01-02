//! Works out why a host will not connect, one step at a time, stopping at the first failure.
//!
//! Nothing here writes to the SSH config or `known_hosts`, or asks for a password.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use sshconf::ResolvedHost;

use crate::status::{self, ProbeError};

/// Longer than `ConnectTimeout`, as a jump host adds its own connection before that one.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(30);
const POLL_STEP: Duration = Duration::from_millis(50);
const OUTPUT_WAIT: Duration = Duration::from_secs(2);
const MAX_OUTPUT_BYTES: u64 = 16 * 1024;
/// The exit code `ssh` uses for its own failures; any other comes from the host.
const SSH_FAILED: i32 = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
	Passed,
	/// Worth knowing, but not proof that connecting will fail.
	Warning,
	Failed,
	Skipped,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
	pub title: &'static str,
	pub outcome: Outcome,
	pub message: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
	pub steps: Vec<Step>,
	/// A command the user may choose to run themselves. Hop never runs it.
	pub fix_command: Option<String>,
	/// What `ssh` printed during the test sign-in.
	pub output: Option<String>,
}

impl Diagnosis {
	fn push(&mut self, title: &'static str, outcome: Outcome, message: impl Into<String>) {
		self.steps.push(Step {
			title,
			outcome,
			message: message.into(),
		});
	}
}

const SETTINGS: &str = "Final settings";
const KEYS: &str = "Key file";
const LOOKUP: &str = "Name lookup";
const PORT: &str = "Port";
const SIGN_IN: &str = "Test sign-in";

/// `name` must already be a host in the config. `missing_keys` are the key files its block
/// names that are not on this computer.
pub fn diagnose(ssh: &Path, name: &str, missing_keys: &[String]) -> Diagnosis {
	let mut diagnosis = Diagnosis::default();
	let resolved = match sshconf::resolve(ssh, name) {
		Ok(resolved) => resolved,
		Err(error) => {
			diagnosis.push(SETTINGS, Outcome::Failed, error.to_string());
			return diagnosis;
		}
	};
	diagnosis.push(SETTINGS, Outcome::Passed, describe(&resolved));

	if missing_keys.is_empty() {
		diagnosis.push(KEYS, Outcome::Passed, "No key file named here is missing.");
	}
	else {
		diagnosis.push(
			KEYS,
			Outcome::Warning,
			format!("Not on this computer: {}", missing_keys.join(", ")),
		);
	}

	if check_network(&mut diagnosis, &resolved) {
		check_sign_in(&mut diagnosis, ssh, name, &resolved);
	}
	else {
		diagnosis.push(
			SIGN_IN,
			Outcome::Skipped,
			"Not tried, as an earlier step failed.",
		);
	}

	diagnosis
}

fn describe(resolved: &ResolvedHost) -> String {
	let user = resolved.user.as_deref().unwrap_or("(default user)");
	format!("{user}@{} on port {}", resolved.host_name, resolved.port)
}

/// Returns false when there is no point trying to sign in.
fn check_network(diagnosis: &mut Diagnosis, resolved: &ResolvedHost) -> bool {
	let through = match &resolved.proxy_jump {
		Some(jump) => Some(format!("the jump host {jump}")),
		None => resolved
			.uses_proxy_command
			.then(|| "a ProxyCommand".to_string()),
	};
	if let Some(through) = through {
		let message = format!("Reached through {through}, so the sign-in test covers this.");
		diagnosis.push(LOOKUP, Outcome::Skipped, message.clone());
		diagnosis.push(PORT, Outcome::Skipped, message);
		return true;
	}

	match status::probe(&resolved.host_name, resolved.port) {
		Ok(latency_ms) => {
			diagnosis.push(LOOKUP, Outcome::Passed, "The address was found.");
			let message = format!("Port {} answered in {latency_ms} ms.", resolved.port);
			diagnosis.push(PORT, Outcome::Passed, message);
			true
		}
		Err(ProbeError::Lookup(error)) => {
			let message = format!(
				"Could not find {}. Check the address, and your network or VPN. ({error})",
				resolved.host_name
			);
			diagnosis.push(LOOKUP, Outcome::Failed, message);
			diagnosis.push(PORT, Outcome::Skipped, "There is no address to try.");
			false
		}
		Err(ProbeError::Connect(error)) => {
			diagnosis.push(LOOKUP, Outcome::Passed, "The address was found.");
			let message = format!(
				"Nothing answered on port {}. Check the machine is on, SSH is running on it and \
				 no firewall is in the way. ({error})",
				resolved.port
			);
			diagnosis.push(PORT, Outcome::Failed, message);
			false
		}
	}
}

/// Options are given on the command line, so they win over anything in the config.
fn sign_in_args(name: &str) -> Vec<String> {
	let mut args = vec!["-T".to_string()];
	for option in [
		// Fail at once where a person would be asked for something.
		"BatchMode=yes",
		"ConnectTimeout=10",
		// The test must never add or change a host key.
		"StrictHostKeyChecking=yes",
		"UpdateHostKeys=no",
		// Only signing in is being tested.
		"ClearAllForwardings=yes",
		"ForwardAgent=no",
		"PermitLocalCommand=no",
		"RemoteCommand=none",
		"ControlMaster=no",
		"ControlPath=none",
		// Enough to say why it failed, without printing a banner the server chose.
		"LogLevel=ERROR",
	] {
		args.push("-o".to_string());
		args.push(option.to_string());
	}
	args.push(name.to_string());
	args.push("exit".to_string());
	args
}

struct Attempt {
	/// None when `ssh` was stopped for taking too long.
	status: Option<ExitStatus>,
	output: String,
}

fn run_sign_in(ssh: &Path, name: &str) -> io::Result<Attempt> {
	let mut command = Command::new(ssh);
	command
		.args(sign_in_args(name))
		// Stops a jump host's own `ssh` from opening a password window.
		.env("SSH_ASKPASS_REQUIRE", "never")
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::piped());
	hide_console(&mut command);
	let mut child = command.spawn()?;

	// Read on another thread, as a jump host's `ssh` can hold the pipe open after this one ends.
	let (sender, receiver) = mpsc::channel();
	if let Some(stderr) = child.stderr.take() {
		thread::spawn(move || {
			let mut bytes = Vec::new();
			let read = stderr.take(MAX_OUTPUT_BYTES).read_to_end(&mut bytes);
			let text = match read {
				Ok(_) => String::from_utf8_lossy(&bytes).trim().to_string(),
				Err(error) => format!("Could not read what ssh printed: {error}"),
			};
			// The receiver has gone only if this took too long to be of use.
			let _ = sender.send(text);
		});
	}

	let started = Instant::now();
	let status = loop {
		if let Some(status) = child.try_wait()? {
			break Some(status);
		}

		if started.elapsed() >= SIGN_IN_LIMIT {
			child.kill()?;
			child.wait()?;
			break None;
		}

		thread::sleep(POLL_STEP);
	};

	Ok(Attempt {
		status,
		output: receiver.recv_timeout(OUTPUT_WAIT).unwrap_or_default(),
	})
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
	use std::os::windows::process::CommandExt;

	const CREATE_NO_WINDOW: u32 = 0x0800_0000;
	command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

fn check_sign_in(diagnosis: &mut Diagnosis, ssh: &Path, name: &str, resolved: &ResolvedHost) {
	let attempt = match run_sign_in(ssh, name) {
		Ok(attempt) => attempt,
		Err(error) => {
			let message = format!("Could not run ssh: {error}");
			diagnosis.push(SIGN_IN, Outcome::Failed, message);
			return;
		}
	};
	diagnosis.output = (!attempt.output.is_empty()).then(|| attempt.output.clone());

	let Some(status) = attempt.status
	else {
		let message = "ssh did not finish in time. A jump host may be waiting for a password.";
		diagnosis.push(SIGN_IN, Outcome::Failed, message);
		return;
	};

	if status.code().is_some_and(|code| code != SSH_FAILED) {
		diagnosis.push(SIGN_IN, Outcome::Passed, "Signed in without any trouble.");
		return;
	}

	let explanation = explain(&attempt.output, resolved.proxy_jump.is_some());
	diagnosis.fix_command = explanation.fix_command;
	diagnosis.push(SIGN_IN, explanation.outcome, explanation.message);
}

struct Explanation {
	outcome: Outcome,
	message: String,
	fix_command: Option<String>,
}

/// Turns what `ssh` printed into advice. The order matters: a changed host key or an exposed
/// key file is the cause of the refusal printed after it.
fn explain(output: &str, jumps: bool) -> Explanation {
	let has = |needles: &[&str]| needles.iter().any(|needle| output.contains(needle));
	let (outcome, message) = if has(&["REMOTE HOST IDENTIFICATION HAS CHANGED"]) {
		return Explanation {
			outcome: Outcome::Failed,
			message: "The host's key has changed since you last connected. That is expected after \
			          reinstalling it, but can also mean something is intercepting the connection. \
			          Remove the old key only if you know why it changed."
				.to_string(),
			fix_command: changed_host(output).map(|host| format!("ssh-keygen -R \"{host}\"")),
		};
	}
	else if has(&["Host key verification failed", "host key is known for"]) {
		(
			Outcome::Warning,
			"This computer has not saved the host's key yet. Press Connect, check the \
			 fingerprint it shows and accept it.",
		)
	}
	else if has(&["UNPROTECTED PRIVATE KEY FILE", "bad permissions"]) {
		(
			Outcome::Failed,
			"ssh ignored a key file because other users can read it. Tighten its permissions.",
		)
	}
	else if let Some(refusal) = output
		.lines()
		.find(|line| line.contains("Permission denied ("))
	{
		if refusal.contains("password") || refusal.contains("keyboard-interactive") {
			(
				Outcome::Warning,
				"The host was reached, but it would ask for a password here, which this test \
				 cannot type. Press Connect to try it.",
			)
		}
		else {
			(
				Outcome::Warning,
				"The host was reached, but no key worked without typing. Either your key is not \
				 authorised there, or it has a passphrase and is not in your SSH agent. Press \
				 Connect: if it asks for a passphrase, the key is fine.",
			)
		}
	}
	else if has(&["Could not resolve hostname"]) {
		(
			Outcome::Failed,
			"ssh could not find an address. Check the address, and your network or VPN.",
		)
	}
	else if has(&["stdio forwarding failed", "open failed"]) {
		(
			Outcome::Failed,
			"The jump host was reached, but it could not reach this host.",
		)
	}
	else if has(&["Connection refused"]) {
		(
			Outcome::Failed,
			"The connection was refused. Check SSH is running on that port.",
		)
	}
	else if has(&["timed out", "No route to host", "Network is unreachable"]) {
		(
			Outcome::Failed,
			"The machine could not be reached. Check it is on, and your network or VPN.",
		)
	}
	else if has(&["no matching"]) {
		(
			Outcome::Failed,
			"This computer and the host share no encryption method. The host's SSH software is \
			 probably very old.",
		)
	}
	else if has(&[
		"Connection closed",
		"Connection reset",
		"kex_exchange_identification",
	]) {
		(
			Outcome::Failed,
			"The host closed the connection early. It may be blocking this computer after failed \
			 attempts, or its SSH service is struggling.",
		)
	}
	else if output.is_empty() {
		(
			Outcome::Failed,
			"ssh failed without saying why. Press Connect to see what happens in a terminal.",
		)
	}
	else {
		(
			Outcome::Failed,
			"ssh failed for a reason Hop does not recognise. What it printed is below.",
		)
	};

	let mut message = message.to_string();
	if jumps {
		message.push_str(
			" This goes through a jump host, so what ssh printed may be about that one instead.",
		);
	}

	Explanation {
		outcome,
		message,
		fix_command: None,
	}
}

/// The name `known_hosts` files the key under. It is offered for copying into a terminal, so
/// anything but the characters a host name can hold is refused.
fn changed_host(output: &str) -> Option<&str> {
	let host = output.lines().find_map(|line| {
		line.trim()
			.strip_prefix("Host key for ")?
			.split_once(" has changed")
			.map(|(host, _)| host)
	})?;
	let safe = !host.is_empty()
		&& !host.starts_with('-')
		&& host
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c));
	safe.then_some(host)
}

#[cfg(test)]
mod tests {
	use super::*;

	const CHANGED: &str = "@@@@@@@@@@@\r\n\
		@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
		Offending ED25519 key in /home/me/.ssh/known_hosts:3\r\n\
		Host key for [192.0.2.5]:2222 has changed and you have requested strict checking.\r\n\
		Host key verification failed.\r\n";

	#[test]
	fn a_changed_host_key_offers_the_removal_command() {
		let explanation = explain(CHANGED, false);
		assert_eq!(explanation.outcome, Outcome::Failed);
		assert_eq!(
			explanation.fix_command.as_deref(),
			Some("ssh-keygen -R \"[192.0.2.5]:2222\"")
		);
	}

	#[test]
	fn an_odd_host_name_is_never_put_in_a_command() {
		for host in ["a\"; calc", "$(calc)", "-f", "a b"] {
			let output = format!("Host key for {host} has changed and you have requested");
			assert_eq!(changed_host(&output), None, "{host}");
		}
	}

	#[test]
	fn refusals_are_not_reported_as_broken() {
		for methods in ["publickey", "publickey,password"] {
			let output = format!("me@nas: Permission denied ({methods}).");
			assert_eq!(explain(&output, false).outcome, Outcome::Warning);
		}
		let unknown = "No ED25519 host key is known for nas and you have requested strict \
		               checking.\nHost key verification failed.";
		assert_eq!(explain(unknown, false).outcome, Outcome::Warning);
	}

	#[test]
	fn common_failures_are_recognised() {
		for (output, expected) in [
			(
				"ssh: connect to host nas port 22: Connection refused",
				"refused",
			),
			(
				"ssh: connect to host nas port 22: Connection timed out",
				"could not be reached",
			),
			(
				"ssh: Could not resolve hostname nas: No such host",
				"find an address",
			),
			(
				"channel 0: open failed: connect failed",
				"jump host was reached",
			),
			(
				"Unable to negotiate: no matching key exchange method found.",
				"encryption method",
			),
			(
				"kex_exchange_identification: read: Connection reset",
				"closed the connection",
			),
			("something new", "does not recognise"),
			("", "without saying why"),
		] {
			let explanation = explain(output, false);
			assert_eq!(explanation.outcome, Outcome::Failed, "{output}");
			assert!(explanation.message.contains(expected), "{output}");
			assert!(explanation.fix_command.is_none());
		}
	}

	#[test]
	fn the_test_sign_in_cannot_prompt_or_save_host_keys() {
		let args = sign_in_args("nas");
		for option in [
			"BatchMode=yes",
			"StrictHostKeyChecking=yes",
			"UpdateHostKeys=no",
			"ClearAllForwardings=yes",
		] {
			assert!(args.iter().any(|arg| arg == option), "{option}");
		}
		assert_eq!(args[args.len() - 2..], ["nas", "exit"]);
	}
}
