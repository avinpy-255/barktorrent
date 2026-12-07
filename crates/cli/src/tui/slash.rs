//! Appendix C slash command tokenizer, parser, tab completion, and inline hints (`§13.5`–`§13.6`).

use std::path::PathBuf;

use bark_core::config::Config;
use bark_core::parse_rate;
use bark_core::paths::expand_tilde;
use bark_proto::{SelectorDto, TorrentState};

use crate::commands::{parse_id_or_prefix, parse_state};
use crate::tui::state::{CompletionItem, TuiState};

/// Parsed slash command or bare add input (`Appendix C`, `§13.6`).
#[derive(Debug, Clone, PartialEq)]
pub enum SlashCommand {
    Add {
        source: String,
        paused: bool,
        to: Option<PathBuf>,
        sequential: bool,
        show_dialog: bool,
    },
    List {
        state: Option<TorrentState>,
    },
    Info {
        selector: SelectorDto,
    },
    Pause {
        selector: Option<SelectorDto>,
    },
    Resume {
        selector: Option<SelectorDto>,
    },
    Remove {
        selector: Option<SelectorDto>,
        delete_files: bool,
    },
    Recheck {
        selector: Option<SelectorDto>,
    },
    Move {
        selector: SelectorDto,
        dest: PathBuf,
    },
    Rename {
        selector: SelectorDto,
        name: String,
    },
    Trackers {
        selector: SelectorDto,
        add: Option<String>,
        remove: Option<String>,
    },
    LimitGlobal {
        down: Option<Option<u64>>,
        up: Option<Option<u64>>,
    },
    LimitAlt {
        on: bool,
    },
    Filter {
        text: String,
    },
    Label {
        selector: SelectorDto,
        add: bool,
        label: String,
    },
    Config {
        key: Option<String>,
        value: Option<String>,
    },
    WebUi,
    Theme {
        name: String,
    },
    Help {
        command: Option<String>,
    },
    Quit {
        stop_daemon: bool,
    },
    DeferredM3 {
        name: String,
    },
}

/// Tokenizes one command line following Appendix C quoting and backslash-escape rules.
pub fn tokenize(input: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            '"' => {
                in_token = true;
                let mut closed = false;
                let iter = chars.by_ref();
                while let Some(qc) = iter.next() {
                    if qc == '\\' {
                        if let Some(next) = iter.next() {
                            current.push(next);
                        }
                    } else if qc == '"' {
                        closed = true;
                        break;
                    } else {
                        current.push(qc);
                    }
                }
                if !closed {
                    return Err("unterminated double quote".to_owned());
                }
            }
            '\'' => {
                in_token = true;
                let mut closed = false;
                for qc in chars.by_ref() {
                    if qc == '\'' {
                        closed = true;
                        break;
                    } else {
                        current.push(qc);
                    }
                }
                if !closed {
                    return Err("unterminated single quote".to_owned());
                }
            }
            '\\' => {
                in_token = true;
                if let Some(next) = chars.next() {
                    current.push(next);
                } else {
                    current.push('\\');
                }
            }
            other => {
                in_token = true;
                current.push(other);
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Parses multi-line paste text into candidate torrent sources if >= 2 non-empty lines exist (`§13.5`).
#[must_use]
pub fn extract_pasted_sources(raw: &str) -> Option<Vec<String>> {
    if !raw.contains('\n') {
        return None;
    }
    let items: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && looks_like_source(l))
        .map(str::to_owned)
        .collect();
    if items.is_empty() {
        None
    } else {
        Some(items)
    }
}

#[must_use]
pub fn looks_like_source(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.starts_with("magnet:?")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
    {
        return true;
    }
    let expanded = expand_tilde(trimmed);
    expanded.exists()
}

/// Parses a single submitted prompt line (`Appendix C`).
pub fn parse_prompt_line(raw: &str) -> Result<SlashCommand, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty input".to_owned());
    }

    if !trimmed.starts_with('/') {
        if looks_like_source(trimmed) {
            return Ok(SlashCommand::Add {
                source: trimmed.to_owned(),
                paused: false,
                to: None,
                sequential: false,
                show_dialog: true,
            });
        }
        return Err("Unknown input. Type /help".to_owned());
    }

    let tokens = tokenize(trimmed)?;
    let cmd = tokens
        .first()
        .map(|s| s.trim_start_matches('/').to_ascii_lowercase())
        .unwrap_or_default();
    let args = &tokens[1..];

    match cmd.as_str() {
        "add" => parse_add_args(args),
        "list" | "ls" => {
            if let Some(st_raw) = args.first() {
                let st = parse_state(st_raw).map_err(|e| e.to_string())?;
                Ok(SlashCommand::List { state: Some(st) })
            } else {
                Ok(SlashCommand::List { state: None })
            }
        }
        "info" => {
            let sel = parse_single_selector(args.first().map(String::as_str))?;
            Ok(SlashCommand::Info { selector: sel })
        }
        "pause" => Ok(SlashCommand::Pause {
            selector: parse_optional_selector(args)?,
        }),
        "resume" => Ok(SlashCommand::Resume {
            selector: parse_optional_selector(args)?,
        }),
        "remove" | "rm" => {
            let mut delete_files = false;
            let mut sel_toks = Vec::new();
            for a in args {
                if a == "--delete-files" {
                    delete_files = true;
                } else {
                    sel_toks.push(a.as_str());
                }
            }
            let selector = if sel_toks.is_empty() {
                None
            } else {
                Some(parse_many_selectors(&sel_toks)?)
            };
            Ok(SlashCommand::Remove {
                selector,
                delete_files,
            })
        }
        "recheck" => Ok(SlashCommand::Recheck {
            selector: parse_optional_selector(args)?,
        }),
        "move" => {
            if args.len() < 2 {
                return Err("usage: /move <id> <dir>".to_owned());
            }
            let selector = parse_single_selector(Some(args[0].as_str()))?;
            let dest = expand_tilde(&args[1]);
            Ok(SlashCommand::Move { selector, dest })
        }
        "rename" => {
            if args.len() < 2 {
                return Err("usage: /rename <id> <name>".to_owned());
            }
            let selector = parse_single_selector(Some(args[0].as_str()))?;
            let name = args[1..].join(" ");
            Ok(SlashCommand::Rename { selector, name })
        }
        "trackers" => {
            let selector = parse_single_selector(args.first().map(String::as_str))?;
            if args.len() == 1 {
                return Ok(SlashCommand::Trackers {
                    selector,
                    add: None,
                    remove: None,
                });
            }
            if args.len() < 3 {
                return Err("usage: /trackers <id> [add|rm <url>]".to_owned());
            }
            match args[1].to_ascii_lowercase().as_str() {
                "add" => Ok(SlashCommand::Trackers {
                    selector,
                    add: Some(args[2].clone()),
                    remove: None,
                }),
                "rm" | "remove" => Ok(SlashCommand::Trackers {
                    selector,
                    add: None,
                    remove: Some(args[2].clone()),
                }),
                other => Err(format!(
                    "unknown /trackers action \"{other}\" (expected add or rm)"
                )),
            }
        }
        "limit" => parse_limit_args(args),
        "filter" => Ok(SlashCommand::Filter {
            text: args.join(" "),
        }),
        "label" => {
            if args.len() < 3 {
                return Err("usage: /label <id> <add|rm> <label>".to_owned());
            }
            let selector = parse_single_selector(Some(args[0].as_str()))?;
            let add = match args[1].to_ascii_lowercase().as_str() {
                "add" => true,
                "rm" | "remove" => false,
                other => {
                    return Err(format!(
                        "unknown /label action \"{other}\" (expected add or rm)"
                    ));
                }
            };
            Ok(SlashCommand::Label {
                selector,
                add,
                label: args[2].clone(),
            })
        }
        "config" => Ok(SlashCommand::Config {
            key: args.first().cloned(),
            value: args.get(1).cloned(),
        }),
        "webui" => Ok(SlashCommand::WebUi),
        "theme" => {
            let name = args
                .first()
                .ok_or_else(|| "usage: /theme <bark|bark-light|mono|path>".to_owned())?;
            Ok(SlashCommand::Theme { name: name.clone() })
        }
        "help" | "?" => Ok(SlashCommand::Help {
            command: args.first().map(|s| s.trim_start_matches('/').to_owned()),
        }),
        "quit" | "q" | "exit" => Ok(SlashCommand::Quit {
            stop_daemon: args.iter().any(|a| a == "--stop"),
        }),
        "schedule" | "rss" | "stream" => Ok(SlashCommand::DeferredM3 { name: cmd }),
        other => Err(format!("Unknown slash command \"/{other}\". Type /help")),
    }
}

fn parse_add_args(args: &[String]) -> Result<SlashCommand, String> {
    let mut source: Option<String> = None;
    let mut paused = false;
    let mut to: Option<PathBuf> = None;
    let mut sequential = false;
    let mut any_flag = false;

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--paused" {
            paused = true;
            any_flag = true;
        } else if a == "--seq" || a == "--sequential" {
            sequential = true;
            any_flag = true;
        } else if let Some(val) = a.strip_prefix("--to=") {
            to = Some(expand_tilde(val));
            any_flag = true;
        } else if a == "--to" {
            i += 1;
            let val = args
                .get(i)
                .ok_or_else(|| "expected directory after --to".to_owned())?;
            to = Some(expand_tilde(val));
            any_flag = true;
        } else if a.starts_with("--") {
            return Err(format!("unknown /add option \"{a}\""));
        } else if source.is_none() {
            source = Some(a.clone());
        } else {
            return Err(format!("unexpected extra argument \"{a}\""));
        }
        i += 1;
    }

    let source = source.ok_or_else(|| {
        "usage: /add <magnet|path|url> [--paused] [--to <dir>] [--seq]".to_owned()
    })?;
    Ok(SlashCommand::Add {
        source,
        paused,
        to,
        sequential,
        show_dialog: !any_flag,
    })
}

fn parse_limit_args(args: &[String]) -> Result<SlashCommand, String> {
    if args.len() < 2 {
        return Err("usage: /limit down|up <rate> | /limit alt on|off".to_owned());
    }
    match args[0].to_ascii_lowercase().as_str() {
        "alt" => match args[1].to_ascii_lowercase().as_str() {
            "on" | "true" | "1" => Ok(SlashCommand::LimitAlt { on: true }),
            "off" | "false" | "0" => Ok(SlashCommand::LimitAlt { on: false }),
            other => Err(format!("expected `on` or `off`, got \"{other}\"")),
        },
        "down" | "dl" => {
            let bps = parse_rate(&args[1]).map_err(|e| e.to_string())?;
            Ok(SlashCommand::LimitGlobal {
                down: Some(bps),
                up: None,
            })
        }
        "up" | "ul" => {
            let bps = parse_rate(&args[1]).map_err(|e| e.to_string())?;
            Ok(SlashCommand::LimitGlobal {
                down: None,
                up: Some(bps),
            })
        }
        other => Err(format!(
            "unknown /limit target \"{other}\" (expected down, up, or alt)"
        )),
    }
}

fn parse_single_selector(raw: Option<&str>) -> Result<SelectorDto, String> {
    let raw = raw.ok_or_else(|| "torrent ID or hash prefix is required".to_owned())?;
    let sel = parse_id_or_prefix(raw).map_err(|e| e.to_string())?;
    match sel {
        SelectorDto::One(_) | SelectorDto::HashPrefix(_) => Ok(sel),
        _ => Err(format!("expected single torrent ID, got \"{raw}\"")),
    }
}

fn parse_optional_selector(args: &[String]) -> Result<Option<SelectorDto>, String> {
    if args.is_empty() {
        return Ok(None);
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(Some(parse_many_selectors(&refs)?))
}

fn parse_many_selectors(args: &[&str]) -> Result<SelectorDto, String> {
    if args.len() == 1 && args[0].eq_ignore_ascii_case("all") {
        return Ok(SelectorDto::All);
    }
    if args.len() == 1 {
        return parse_id_or_prefix(args[0]).map_err(|e| e.to_string());
    }
    let joined = args.join(",");
    parse_id_or_prefix(&joined).map_err(|e| e.to_string())
}

/// Returns an inline ghost hint for the current prompt input (`§13.5`).
#[must_use]
pub fn inline_hint(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('/') {
        return None;
    }
    match trimmed {
        "/add " => Some("<magnet|path|url> [--paused] [--to <dir>] [--seq]"),
        "/list " => Some("[downloading|seeding|paused|queued|error|completed]"),
        "/info " => Some("<id|hash-prefix>"),
        "/pause " | "/resume " | "/recheck " => Some("[id...|all]"),
        "/remove " => Some("[id...] [--delete-files]"),
        "/move " => Some("<id> <dest-dir>"),
        "/rename " => Some("<id> <new-name>"),
        "/trackers " => Some("<id> [add|rm <url>]"),
        "/limit " => Some("down|up <rate> | alt on|off"),
        "/limit down " | "/limit up " => Some("<rate> (e.g. 5M, 800K, unlimited)"),
        "/limit alt " => Some("on | off"),
        "/filter " => Some("<name substring, empty to clear>"),
        "/label " => Some("<id> <add|rm> <label>"),
        "/config " => Some("[key [value]]"),
        "/theme " => Some("<bark|bark-light|mono|path>"),
        "/help " => Some("[command]"),
        "/quit " => Some("[--stop]"),
        _ => None,
    }
}

/// Computes Tab-completion candidates for the current prompt line (`§13.5`).
#[must_use]
pub fn complete_input(line: &str, state: &TuiState) -> Vec<CompletionItem> {
    if !line.starts_with('/') {
        return Vec::new();
    }

    let trailing_space = line.ends_with(' ');
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.is_empty() || (parts.len() == 1 && !trailing_space) {
        let prefix = parts.first().copied().unwrap_or("/");
        return SLASH_HELP
            .iter()
            .filter(|(cmd, _)| cmd.starts_with(prefix))
            .map(|(cmd, desc)| CompletionItem {
                insert_text: format!("{cmd} "),
                display: (*cmd).to_owned(),
                hint: (*desc).to_owned(),
            })
            .collect();
    }

    let cmd = parts[0];
    let arg_idx = if trailing_space {
        parts.len()
    } else {
        parts.len() - 1
    };
    let partial = if trailing_space {
        ""
    } else {
        parts[parts.len() - 1]
    };

    match (cmd, arg_idx) {
        ("/add", 1) => complete_filesystem_path("/add ", partial),
        ("/move", 2) => {
            let prefix = format!("/move {} ", parts.get(1).copied().unwrap_or(""));
            complete_filesystem_path(&prefix, partial)
        }
        ("/list" | "/ls", 1) => {
            const STATES: [&str; 8] = [
                "downloading",
                "seeding",
                "paused",
                "queued",
                "checking",
                "fetching-metadata",
                "completed",
                "error",
            ];
            STATES
                .iter()
                .filter(|s| s.starts_with(partial))
                .map(|s| CompletionItem {
                    insert_text: format!("/list {s}"),
                    display: (*s).to_owned(),
                    hint: "state".to_owned(),
                })
                .collect()
        }
        (
            "/info" | "/pause" | "/resume" | "/remove" | "/recheck" | "/move" | "/rename"
            | "/trackers" | "/label",
            1,
        ) => {
            let mut out: Vec<CompletionItem> = state
                .torrents
                .iter()
                .filter(|t| {
                    t.id.to_string().starts_with(partial)
                        || t.name
                            .to_ascii_lowercase()
                            .contains(&partial.to_ascii_lowercase())
                })
                .take(12)
                .map(|t| CompletionItem {
                    insert_text: format!("{cmd} {} ", t.id),
                    display: format!("{} ({})", t.id, t.name),
                    hint: format!("{:?}", t.state).to_ascii_lowercase(),
                })
                .collect();
            if matches!(cmd, "/pause" | "/resume") && "all".starts_with(partial) {
                out.push(CompletionItem {
                    insert_text: format!("{cmd} all"),
                    display: "all".to_owned(),
                    hint: "all torrents".to_owned(),
                });
            }
            out
        }
        ("/label", 2) | ("/trackers", 2) => ["add", "rm"]
            .iter()
            .filter(|a| a.starts_with(partial))
            .map(|a| CompletionItem {
                insert_text: format!("{cmd} {} {a} ", parts.get(1).copied().unwrap_or("")),
                display: (*a).to_owned(),
                hint: "action".to_owned(),
            })
            .collect(),
        ("/label", 3) => state
            .distinct_labels()
            .into_iter()
            .filter(|l| l.starts_with(partial))
            .map(|l| CompletionItem {
                insert_text: format!(
                    "/label {} {} {l}",
                    parts.get(1).copied().unwrap_or(""),
                    parts.get(2).copied().unwrap_or("add")
                ),
                display: l,
                hint: "label".to_owned(),
            })
            .collect(),
        ("/limit", 1) => ["down", "up", "alt"]
            .iter()
            .filter(|k| k.starts_with(partial))
            .map(|k| CompletionItem {
                insert_text: format!("/limit {k} "),
                display: (*k).to_owned(),
                hint: "target".to_owned(),
            })
            .collect(),
        ("/limit", 2) if parts.get(1).copied() == Some("alt") => ["on", "off"]
            .iter()
            .filter(|v| v.starts_with(partial))
            .map(|v| CompletionItem {
                insert_text: format!("/limit alt {v}"),
                display: (*v).to_owned(),
                hint: "alt speed".to_owned(),
            })
            .collect(),
        ("/theme", 1) => ["bark", "bark-light", "mono"]
            .iter()
            .filter(|t| t.starts_with(partial))
            .map(|t| CompletionItem {
                insert_text: format!("/theme {t}"),
                display: (*t).to_owned(),
                hint: "theme".to_owned(),
            })
            .collect(),
        ("/config", 1) => known_dotted_config_keys()
            .into_iter()
            .filter(|k| k.starts_with(partial))
            .take(12)
            .map(|k| CompletionItem {
                insert_text: format!("/config {k} "),
                display: k,
                hint: "config key".to_owned(),
            })
            .collect(),
        ("/help", 1) => SLASH_HELP
            .iter()
            .map(|(c, d)| (c.trim_start_matches('/'), *d))
            .filter(|(c, _)| c.starts_with(partial))
            .map(|(c, d)| CompletionItem {
                insert_text: format!("/help {c}"),
                display: c.to_owned(),
                hint: d.to_owned(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn complete_filesystem_path(cmd_prefix: &str, partial: &str) -> Vec<CompletionItem> {
    let unescaped = partial.replace("\\ ", " ");
    let expanded = expand_tilde(&unescaped);
    let (search_dir, file_prefix) =
        if unescaped.ends_with('/') || unescaped.ends_with('\\') || expanded.is_dir() {
            (expanded, String::new())
        } else {
            let dir = expanded
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            let prefix = expanded
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (dir, prefix)
        };

    let Ok(entries) = std::fs::read_dir(&search_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten().take(40) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&file_prefix) {
            continue;
        }
        let mut full = entry.path().to_string_lossy().into_owned();
        let is_dir = entry.path().is_dir();
        if is_dir && !full.ends_with(std::path::MAIN_SEPARATOR) {
            full.push(std::path::MAIN_SEPARATOR);
        }
        let escaped = full.replace(' ', "\\ ");
        out.push(CompletionItem {
            insert_text: format!("{cmd_prefix}{escaped}"),
            display: name,
            hint: if is_dir { "dir" } else { "file" }.to_owned(),
        });
    }
    out.sort_by(|a, b| a.display.cmp(&b.display));
    out.truncate(12);
    out
}

fn known_dotted_config_keys() -> Vec<String> {
    let val = serde_json::to_value(Config::default()).unwrap_or_default();
    let mut keys = Vec::new();
    if let Some(root) = val.as_object() {
        for (sec, inner) in root {
            if let Some(obj) = inner.as_object() {
                for sub in obj.keys() {
                    keys.push(format!("{sec}.{sub}"));
                }
            }
        }
    }
    keys.sort();
    keys
}

/// Documentation table for `/help` and completion hints (`§13.6`).
pub const SLASH_HELP: &[(&str, &str)] = &[
    ("/add", "<magnet|path|url> [--paused] [--to <dir>] [--seq]"),
    ("/list", "[state] — reset or filter by state"),
    ("/info", "<id> — open details panel for torrent"),
    ("/pause", "[id...|all] — pause selected or given torrents"),
    ("/resume", "[id...|all] — resume selected or given torrents"),
    (
        "/remove",
        "[id...] [--delete-files] — remove with confirmation",
    ),
    ("/recheck", "[id] — force piece hash recheck"),
    ("/move", "<id> <dir> — move storage directory"),
    ("/rename", "<id> <name> — rename torrent display name"),
    ("/trackers", "<id> [add|rm <url>] — view or edit trackers"),
    ("/limit", "down|up <rate> | alt on|off — global rate limits"),
    ("/filter", "<text> — filter list by name"),
    ("/label", "<id> <add|rm> <label> — manage torrent labels"),
    ("/config", "[key [value]] — view or edit settings"),
    ("/webui", "show Web UI status and bind address"),
    ("/theme", "<bark|bark-light|mono|path> — switch theme live"),
    ("/schedule", "bandwidth schedule editor (M3)"),
    ("/rss", "RSS feed & rule manager (M3)"),
    ("/stream", "<id> [file] — start media stream (M3)"),
    ("/help", "[command] — show keyboard shortcuts and commands"),
    ("/quit", "[--stop] — exit TUI (optionally stop daemon)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_and_escaped_slash_commands() {
        let cmd = parse_prompt_line(r#"/move 3 ~/My\ Downloads/Ubuntu\ 24"#).unwrap();
        match cmd {
            SlashCommand::Move { selector, dest } => {
                assert_eq!(selector, SelectorDto::One(3));
                assert!(dest.to_string_lossy().contains("My Downloads/Ubuntu 24"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        let ren = parse_prompt_line(r#"/rename 2 "Debian 12 Netinst""#).unwrap();
        assert_eq!(
            ren,
            SlashCommand::Rename {
                selector: SelectorDto::One(2),
                name: "Debian 12 Netinst".to_owned()
            }
        );

        let bare = parse_prompt_line(&format!("magnet:?xt=urn:btih:{}", "a".repeat(40))).unwrap();
        assert!(matches!(
            bare,
            SlashCommand::Add {
                show_dialog: true,
                ..
            }
        ));

        let err = parse_prompt_line("not a command").unwrap_err();
        assert_eq!(err, "Unknown input. Type /help");
    }

    #[test]
    fn extracts_multiline_pasted_magnets() {
        let paste = format!(
            "magnet:?xt=urn:btih:{}\n\nhttps://example.org/ubuntu.torrent\n",
            "1".repeat(40)
        );
        let found = extract_pasted_sources(&paste).unwrap();
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn completes_slash_commands_and_ids() {
        let state = TuiState::new(
            Config::default(),
            crate::tui::theme::Theme::bark(crate::tui::theme::ColorDepth::Truecolor, true),
            crate::tui::state::PromptHistory::in_memory(10),
        );
        let items = complete_input("/th", &state);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].insert_text, "/theme ");
        assert_eq!(inline_hint("/limit "), Some("down|up <rate> | alt on|off"));
    }
}
