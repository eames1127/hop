use serde::{Deserialize, Serialize};

use crate::name::is_valid_host_name;

/// Hop's own notes about a host, stored as `# key: value` comments inside its block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostMeta {
	pub description: Option<String>,
	pub tags: Vec<String>,
	pub favourite: bool,
	pub forwards: Vec<Forward>,
	#[serde(default)]
	pub commands: Vec<SavedCommand>,
	pub added: Option<String>,
}

/// Written straight after the spec when a forward should open as Hop starts. A Hop that predates
/// the flag reads it as the start of the label, so the forward still works there.
const AUTO_START_MARKER: &str = "[auto]";

/// A saved local port forward, written as `# forward: 5001:localhost:5001 Admin UI`, or
/// `# forward: 5001:localhost:5001 [auto] Admin UI` when it opens as Hop starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
	pub local_port: u16,
	pub remote_host: String,
	pub remote_port: u16,
	pub label: String,
	#[serde(default)]
	pub auto_start: bool,
}

impl Forward {
	pub fn parse(text: &str) -> Option<Forward> {
		let text = text.trim();
		let (spec, label) = match text.split_once(char::is_whitespace) {
			Some((spec, label)) => (spec, label.trim()),
			None => (text, ""),
		};
		let mut parts = spec.split(':');
		let local_port = parts.next()?.parse().ok()?;
		let remote_host = parts.next()?.to_string();
		let remote_port = parts.next()?.parse().ok()?;
		if parts.next().is_some() {
			return None;
		}

		let (auto_start, label) = split_auto_start(label);
		let forward = Forward {
			local_port,
			remote_host,
			remote_port,
			label: label.to_string(),
			auto_start,
		};
		if forward.is_valid() {
			Some(forward)
		}
		else {
			None
		}
	}

	pub fn is_valid(&self) -> bool {
		self.local_port != 0
			&& self.remote_port != 0
			&& is_valid_host_name(&self.remote_host)
			&& !self.label.contains(['\r', '\n'])
	}

	/// The `-L` argument for `ssh`.
	pub fn spec(&self) -> String {
		format!(
			"{}:{}:{}",
			self.local_port, self.remote_host, self.remote_port
		)
	}

	fn to_comment_value(&self) -> String {
		let mut value = self.spec();
		if self.auto_start {
			value.push(' ');
			value.push_str(AUTO_START_MARKER);
		}
		let label = self.label.trim();
		if !label.is_empty() {
			value.push(' ');
			value.push_str(label);
		}
		value
	}
}

/// Only a whole `[auto]` word counts, so a label such as `[auto]matic` is left alone.
fn split_auto_start(label: &str) -> (bool, &str) {
	match label.strip_prefix(AUTO_START_MARKER) {
		Some("") => (true, ""),
		Some(rest) if rest.starts_with(char::is_whitespace) => (true, rest.trim()),
		_ => (false, label),
	}
}

pub const MAX_COMMAND_LABEL_CHARS: usize = 100;
pub const MAX_COMMAND_CHARS: usize = 1000;

/// A command to run on the host, written as `# cmd: Logs | docker logs -f app`. The label ends at
/// the first `|`, so the command itself may use pipes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedCommand {
	pub label: String,
	pub command: String,
}

impl SavedCommand {
	pub fn parse(text: &str) -> Option<SavedCommand> {
		let (label, command) = text.split_once('|')?;
		let saved = SavedCommand {
			label: label.trim().to_string(),
			command: command.trim().to_string(),
		};
		saved.is_valid().then_some(saved)
	}

	/// A leading `-` is refused because `ssh` would read it as one of its own options, some of
	/// which run programs on this computer.
	pub fn is_valid(&self) -> bool {
		is_command_text(&self.label, MAX_COMMAND_LABEL_CHARS)
			&& !self.label.contains('|')
			&& is_command_text(&self.command, MAX_COMMAND_CHARS)
			&& !self.command.starts_with('-')
	}
}

/// One trimmed line, without characters that could make it read differently from how it runs.
fn is_command_text(text: &str, max_chars: usize) -> bool {
	let hidden =
		|c: char| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
	!text.is_empty()
		&& text == text.trim()
		&& text.chars().count() <= max_chars
		&& !text.contains(hidden)
}

/// Reads one comment line as a Hop note and applies it. Returns false for ordinary comments.
pub(crate) fn apply_meta_line(meta: &mut HostMeta, line: &str) -> bool {
	let Some((key, value)) = split_meta_line(line)
	else {
		return false;
	};

	match key {
		"desc" => {
			meta.description = non_empty(value);
		}
		"tags" => {
			meta.tags = split_tags(value);
		}
		"fav" => {
			meta.favourite = value.eq_ignore_ascii_case("true");
		}
		"forward" => match Forward::parse(value) {
			Some(forward) => meta.forwards.push(forward),
			None => return false,
		},
		"cmd" => match SavedCommand::parse(value) {
			Some(command) => meta.commands.push(command),
			None => return false,
		},
		"added" => {
			meta.added = non_empty(value);
		}
		_ => return false,
	}

	true
}

pub(crate) fn is_meta_line(line: &str) -> bool {
	match split_meta_line(line) {
		// `cmd:` is an ordinary enough comment that one Hop cannot read must survive a save.
		Some(("cmd", value)) => SavedCommand::parse(value).is_some(),
		Some(_) => true,
		None => false,
	}
}

fn split_meta_line(line: &str) -> Option<(&str, &str)> {
	let comment = line.trim().strip_prefix('#')?.trim_start();
	let (key, value) = comment.split_once(':')?;
	let key = key.trim();
	if !matches!(key, "desc" | "tags" | "fav" | "forward" | "cmd" | "added") {
		return None;
	}

	Some((key, value.trim()))
}

fn non_empty(value: &str) -> Option<String> {
	if value.is_empty() {
		None
	}
	else {
		Some(value.to_string())
	}
}

pub(crate) fn split_tags(value: &str) -> Vec<String> {
	value
		.split(',')
		.map(str::trim)
		.filter(|tag| !tag.is_empty())
		.map(str::to_string)
		.collect()
}

/// Renders the notes as comment lines, without indentation or line endings.
pub(crate) fn render_meta(meta: &HostMeta) -> Vec<String> {
	let mut lines = Vec::new();
	if let Some(description) = meta.description.as_deref().map(single_line) {
		if !description.is_empty() {
			lines.push(format!("# desc: {description}"));
		}
	}

	let tags: Vec<String> = meta
		.tags
		.iter()
		.map(|tag| single_line(tag).replace(',', " "))
		.map(|tag| tag.trim().to_string())
		.filter(|tag| !tag.is_empty())
		.collect();
	if !tags.is_empty() {
		lines.push(format!("# tags: {}", tags.join(", ")));
	}

	if meta.favourite {
		lines.push("# fav: true".to_string());
	}

	for forward in &meta.forwards {
		lines.push(format!("# forward: {}", forward.to_comment_value()));
	}

	for saved in &meta.commands {
		lines.push(format!("# cmd: {} | {}", saved.label, saved.command));
	}

	if let Some(added) = meta.added.as_deref().map(single_line) {
		if !added.is_empty() {
			lines.push(format!("# added: {added}"));
		}
	}

	lines
}

/// Notes must stay on one line, or they could inject options into the config.
pub(crate) fn single_line(text: &str) -> String {
	text.replace(['\r', '\n'], " ").trim().to_string()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_forward_with_label() {
		let forward = Forward::parse("5001:localhost:5001 Admin UI").unwrap();
		assert_eq!(forward.local_port, 5001);
		assert_eq!(forward.remote_host, "localhost");
		assert_eq!(forward.label, "Admin UI");
		assert_eq!(forward.spec(), "5001:localhost:5001");
	}

	#[test]
	fn refuses_bad_forwards() {
		assert!(Forward::parse("abc:localhost:5001").is_none());
		assert!(Forward::parse("5001:local;host:5001").is_none());
		assert!(Forward::parse("5001:localhost").is_none());
		assert!(Forward::parse("0:localhost:22").is_none());
	}

	#[test]
	fn old_forwards_parse_without_auto_start() {
		let forward = Forward::parse("5001:localhost:5001 Admin UI").unwrap();
		assert!(!forward.auto_start);
		assert_eq!(forward.to_comment_value(), "5001:localhost:5001 Admin UI");
	}

	#[test]
	fn auto_start_round_trips() {
		for text in [
			"5001:localhost:5001 [auto] Admin UI",
			"5001:localhost:5001 [auto]",
		] {
			let forward = Forward::parse(text).unwrap();
			assert!(forward.auto_start, "{text}");
			assert_eq!(forward.to_comment_value(), text);
		}
		let forward = Forward::parse("5001:localhost:5001 [auto]   Admin UI").unwrap();
		assert_eq!(forward.label, "Admin UI");
	}

	#[test]
	fn auto_start_needs_the_whole_marker() {
		let forward = Forward::parse("5001:localhost:5001 [auto]matic").unwrap();
		assert!(!forward.auto_start);
		assert_eq!(forward.label, "[auto]matic");
	}

	#[test]
	fn reads_and_renders_commands() {
		let mut meta = HostMeta::default();
		assert!(apply_meta_line(
			&mut meta,
			"# cmd: Errors | journalctl -p err | tail"
		));
		assert_eq!(meta.commands[0].label, "Errors");
		assert_eq!(meta.commands[0].command, "journalctl -p err | tail");
		assert_eq!(
			render_meta(&meta),
			vec!["# cmd: Errors | journalctl -p err | tail"]
		);
	}

	#[test]
	fn refuses_bad_commands() {
		for text in [
			"no separator",
			"| df -h",
			"Label |",
			"Option | -oProxyCommand=calc",
			"Hidden | echo \u{202e}olleh",
			"Escape | echo \u{1b}[2J",
		] {
			assert!(SavedCommand::parse(text).is_none(), "{text}");
		}
		let long = format!("Long | {}", "x".repeat(MAX_COMMAND_CHARS + 1));
		assert!(SavedCommand::parse(&long).is_none());
	}

	#[test]
	fn unreadable_cmd_comments_are_not_notes() {
		assert!(is_meta_line("# cmd: Disk | df -h"));
		assert!(!is_meta_line("# cmd: run this by hand"));
	}

	#[test]
	fn reads_and_renders_meta() {
		let mut meta = HostMeta::default();
		assert!(apply_meta_line(&mut meta, "\t# desc: Synology NAS"));
		assert!(apply_meta_line(&mut meta, "# tags: home, storage"));
		assert!(apply_meta_line(&mut meta, "# fav: true"));
		assert!(!apply_meta_line(&mut meta, "# just a note"));
		assert_eq!(meta.tags, vec!["home", "storage"]);
		assert!(meta.favourite);
		let rendered = render_meta(&meta);
		assert_eq!(rendered[0], "# desc: Synology NAS");
		assert_eq!(rendered[1], "# tags: home, storage");
	}

	#[test]
	fn newlines_in_notes_cannot_inject_options() {
		let meta = HostMeta {
			description: Some("nice\nProxyCommand calc".to_string()),
			..HostMeta::default()
		};
		assert_eq!(render_meta(&meta), vec!["# desc: nice ProxyCommand calc"]);
	}
}
