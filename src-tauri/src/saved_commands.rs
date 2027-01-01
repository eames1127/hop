//! Turns a saved command into `ssh` arguments that run it and then leave a shell open.
//!
//! The command travels as base64 because Windows Terminal and PowerShell each rewrite quotes and
//! semicolons in their own way. This assumes a Unix-like shell and `base64` on the host.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn ssh_args(name: &str, command: &str) -> Vec<String> {
	let script = remote_script(command);
	[
		"-t",
		// A block with its own RemoteCommand would otherwise refuse the saved one.
		"-o",
		"RemoteCommand=none",
		name,
		&script,
	]
	.map(str::to_string)
	.to_vec()
}

/// `eval $c` is left unquoted with splitting and globbing off, so no quote marks are needed here.
/// Both are switched back on before the command itself runs. Trapping Ctrl+C lets it stop
/// something like `tail -f` and still reach the shell.
fn remote_script(command: &str) -> String {
	let encoded = base64(format!("set +f; unset IFS\n{command}").as_bytes());
	format!(
		"trap : INT; c=$(echo {encoded} | base64 -d); IFS=; set -f; eval $c; \
		 exec ${{SHELL:-/bin/sh}} -l"
	)
}

/// Written out here to avoid a dependency for one small job.
fn base64(bytes: &[u8]) -> String {
	let mut text = String::new();
	for chunk in bytes.chunks(3) {
		let group = chunk.iter().enumerate().fold(0u32, |group, (i, byte)| {
			group | u32::from(*byte) << (16 - 8 * i)
		});
		for i in 0..4 {
			if i <= chunk.len() {
				text.push(char::from(ALPHABET[(group >> (18 - 6 * i)) as usize & 63]));
			}
			else {
				text.push('=');
			}
		}
	}

	text
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn encodes_base64_with_padding() {
		assert_eq!(base64(b""), "");
		assert_eq!(base64(b"f"), "Zg==");
		assert_eq!(base64(b"fo"), "Zm8=");
		assert_eq!(base64(b"foo"), "Zm9v");
		assert_eq!(base64(b"foobar"), "Zm9vYmFy");
	}

	#[test]
	fn command_text_never_reaches_the_local_command_line() {
		let args = ssh_args("nas", "echo \"a\"; rm -rf 'b'");
		assert_eq!(args[..4], ["-t", "-o", "RemoteCommand=none", "nas"]);
		assert!(!args[4].contains(['"', '\'', '\\', '%']));
		assert!(!args[4].contains("rm -rf"));
	}
}
