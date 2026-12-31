use std::ffi::OsString;
use std::fs;
use std::path::Path;

pub(crate) fn handle_internal(args: &[OsString]) -> bool {
    match args.get(1).and_then(|value| value.to_str()) {
        Some("__complete") => {
            let line = args.get(2).and_then(|value| value.to_str()).unwrap_or_default();
            let cursor = args.get(3).and_then(|value| value.to_str()).and_then(|value| value.parse::<usize>().ok()).unwrap_or(line.len());
            for value in complete(line, cursor) { println!("{value}"); }
            true
        }
        Some("completions") => {
            let shell = args.get(2).and_then(|value| value.to_str()).unwrap_or_default();
            if shell.is_empty() || shell == "--help" || shell == "-h" {
                println!("Usage: bro completions <bash|zsh|fish|powershell>");
                println!("Print a shell integration script for contextual Tab completion.");
                return true;
            }
            match script(shell) {
                Some(value) => print!("{value}"),
                None => {
                    eprintln!("unsupported shell '{shell}'; supported shells: bash, zsh, fish, powershell");
                    std::process::exit(2);
                }
            }
            true
        }
        _ => false,
    }
}

pub(crate) fn complete(line: &str, cursor: usize) -> Vec<String> {
    let mut cursor = cursor.min(line.len());
    while !line.is_char_boundary(cursor) { cursor -= 1; }
    let (mut words, current, trailing) = tokenize(&line[..cursor]);
    if words.first().is_some_and(|word| word == "bro") { words.remove(0); }
    let mut candidates = candidates(&words, &current, trailing);
    candidates.sort(); candidates.dedup();
    rank(candidates, &current)
}

fn tokenize(line: &str) -> (Vec<String>, String, bool) {
    let mut words = Vec::new(); let mut current = String::new(); let mut quote = None; let mut escaped = false; let mut started = false;
    for ch in line.chars() {
        if escaped { current.push(ch); escaped = false; started = true; continue; }
        if ch == '\\' && quote != Some('\'') { escaped = true; started = true; continue; }
        if let Some(active) = quote { if ch == active { quote = None; } else { current.push(ch); } started = true; continue; }
        if ch == '\'' || ch == '"' { quote = Some(ch); started = true; }
        else if ch.is_whitespace() { if started { words.push(std::mem::take(&mut current)); started = false; } }
        else { current.push(ch); started = true; }
    }
    if escaped { current.push('\\'); }
    let trailing = !started && !line.is_empty();
    (words, current, trailing)
}

fn candidates(words: &[String], current: &str, trailing: bool) -> Vec<String> {
    const COMMANDS: &[&str] = &["create", "copy", "move", "delete", "restore", "recover", "find", "list", "write", "config", "env", "completions"];
    const FLAGS: &[&str] = &["--force", "-f", "--permanent", "--recursive", "-r", "--verbose", "-v", "--quiet", "-q", "--yes", "-y", "--json", "--dry-run", "--exclude", "-e", "--exclude-defaults", "--cwd", "--config", "--to", "-t", "--auto", "--content", "--help", "-h", "--version", "-V"];
    const FIELDS: &[&str] = &["type", "name", "path", "extension", "size", "modified"];
    const STAGES: &[&str] = &["where", "copy", "move", "delete", "create", "write", "take", "skip", "reverse", "sort"];
    if words.is_empty() {
        let mut values = COMMANDS.iter().map(|v| (*v).into()).collect::<Vec<String>>();
        if current.starts_with('-') { values.extend(FLAGS.iter().map(|v| (*v).into())); }
        return values;
    }
    let mut out = FLAGS.iter().map(|v| (*v).into()).collect::<Vec<String>>();
    let command = words[0].as_str(); let args = &words[1..];
    match command {
        "copy" | "move" => out.extend(["--to".into(), "-t".into()]),
        "find" => out.push("--auto".into()),
        "write" => out.push("--content".into()),
        _ => {}
    }
    if args.is_empty() {
        if matches!(command, "--cwd" | "--config" | "--to" | "-t" | "--exclude" | "-e") {
            out.extend(paths(current));
            return out;
        }
        if command == "recover" { out.extend(["list".into(), "purge".into()]); }
        if command == "completions" {
            out.extend(["bash".into(), "zsh".into(), "fish".into(), "powershell".into()]);
        }
        out.extend(match command { "create"|"copy"|"move"|"delete"|"find"|"list" => vec!["file".into(), "dir".into()], "config"|"env" => vec!["set".into(), "get".into(), "list".into(), "unset".into()], _ => Vec::new() });
        if matches!(command, "create" | "copy" | "move" | "delete" | "restore" | "find" | "list" | "write") {
            out.extend(paths(current));
        }
        return out;
    }
    if let Some(index) = args.iter().rposition(|v| v == "where") {
        let expr = &args[index+1..];
        match expr.last().map(String::as_str) {
            None|Some("and")|Some("or")|Some("(") => { out.extend(FIELDS.iter().map(|v| (*v).into())); out.push("(".into()); out.extend(STAGES.iter().map(|v| (*v).into())); }
            Some("copy" | "move") => out.push("to".into()),
            Some("create" | "delete") => out.extend(["file".into(), "dir".into()]),
            Some("write") => out.push("file".into()),
            Some("sort") => out.extend(["name".into(), "path".into()]),
            Some("take" | "skip") => out.extend(["1".into(), "5".into(), "10".into(), "20".into()]),
            Some("to") => out.extend(paths(current)),
            Some("type") => out.push("=".into()),
            Some("name")|Some("path") => out.extend(["=".into(),"contains".into(),"starts-with".into(),"ends-with".into()]),
            Some("extension") => out.push("=".into()),
            Some("size")|Some("modified") => out.extend(["=".into(),">".into(),">=".into(),"<".into(),"<=".into()]),
            Some("=")|Some("==") if expr.len()>1 && expr[expr.len()-2]=="type" => out.extend(["file".into(),"dir".into()]),
            Some("=")|Some("==") if expr.len()>1 && expr[expr.len()-2]=="extension" => out.extend(["rs".into(),"ts".into(),"js".into(),"json".into(),"md".into(),"toml".into()]),
            Some("=")|Some("==") if expr.len()>1 && (expr[expr.len()-2]=="name" || expr[expr.len()-2]=="path") => out.extend(paths(current)),
            Some("contains"|"starts-with"|"ends-with") => out.extend(paths(current)),
            Some(">")|Some(">=")|Some("<")|Some("<=") => out.extend(["1KB".into(),"10KB".into(),"1MB".into(),"1d".into(),"7d".into(),"24h".into()]),
            _ => out.extend(["and".into(),"or".into(),")".into()]),
        }
        if expr.last().is_some_and(|v| v == "and") && trailing { out.extend(FIELDS.iter().map(|v| (*v).into())); }
        return out;
    }
    if matches!(command, "create" | "copy" | "move" | "delete" | "find" | "list" | "write") {
        if args.last().is_some_and(|value| value.starts_with('-')) {
            if matches!(args.last().map(String::as_str), Some("--cwd" | "--config" | "--exclude" | "-e" | "--to" | "-t")) {
                out.extend(paths(current));
            }
        } else if matches!(command, "copy" | "move" | "create" | "delete" | "find" | "list" | "write") {
            out.extend(paths(current));
        }
    }
    if args.last().is_some_and(|value| value == "and") {
        out.extend(STAGES.iter().map(|value| (*value).into()));
        out.extend(FIELDS.iter().map(|value| (*value).into()));
        return out;
    }
    if (command == "config" || command == "env") && args.first().is_some_and(|value| value == "set") && args.len() >= 2 {
        out.extend(["true".into(), "false".into(), "null".into()]);
    }
    match args.last().map(String::as_str) {
        Some("copy"|"move") => out.push("to".into()),
        Some("sort") => out.extend(["name".into(),"path".into()]),
        Some("recover") => out.extend(["list".into(), "purge".into(), "--older-than".into(), "--all".into(), "--retention".into()]),
        Some("config"|"env") => out.extend(["set".into(),"get".into(),"list".into(),"unset".into()]),
        Some("set"|"get"|"unset") if command == "config" => out.extend(["force".into(),"recursive".into(),"quiet".into(),"verbose".into(),"yes".into(),"excludes".into(),"exclude_defaults".into()]),
        Some("set"|"get"|"unset") if command == "env" => out.extend(["API_ENDPOINT".into(),"API_KEY".into(),"NODE_ENV".into()]),
        Some("write") => out.push("file".into()),
        Some("--cwd" | "--config" | "--exclude" | "-e" | "--to" | "-t") => out.extend(paths(current)),
        Some("file"|"dir"|"directory"|"to") => out.extend(paths(current)),
        Some("set") if command == "config" || command == "env" => out.extend(["true".into(),"false".into(),"null".into()]),
        Some("name"|"path") => out.extend(["=".into(),"contains".into(),"starts-with".into(),"ends-with".into()]),
        Some("type"|"extension") => out.push("=".into()),
        Some("size"|"modified") => out.extend(["=".into(),">".into(),">=".into(),"<".into(),"<=".into()]),
        _ => { out.extend(paths(current)); }
    }
    out
}

fn paths(current: &str) -> Vec<String> {
    let path = Path::new(current); let parent = path.parent().filter(|v| !v.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let prefix = path.file_name().and_then(|v| v.to_str()).unwrap_or_default();
    let Ok(entries) = fs::read_dir(parent) else { return Vec::new() };
    entries.flatten().filter_map(|entry| {
        let name = entry.file_name(); let name = name.to_str()?;
        if !name.to_lowercase().starts_with(&prefix.to_lowercase()) { return None; }
        let mut value = if parent == Path::new(".") { name.to_owned() } else { parent.join(name).to_string_lossy().into_owned() };
        if entry.file_type().ok()?.is_dir() { value.push('/'); }
        Some(value)
    }).collect()
}

fn rank(values: Vec<String>, current: &str) -> Vec<String> {
    let needle = current.to_lowercase();
    let mut scored = values.into_iter().filter_map(|value| {
        let lower = value.to_lowercase();
        let score = if needle.is_empty() || lower.starts_with(&needle) { 0 }
            else if lower.contains(&needle) { 1 }
            else { let distance = distance(&needle, &lower); if distance > (needle.len()/3).max(1) { return None; } 2+distance };
        Some((score,value))
    }).collect::<Vec<_>>();
    scored.sort_by(|a,b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|v| v.1).collect()
}

fn distance(a: &str, b: &str) -> usize {
    let b = b.chars().collect::<Vec<_>>(); let mut prev = (0..=b.len()).collect::<Vec<_>>();
    for (i, ch) in a.chars().enumerate() { let mut row = vec![i+1;b.len()+1]; for (j, other) in b.iter().enumerate() { row[j+1]=(row[j]+1).min(prev[j+1]+1).min(prev[j]+usize::from(ch!=*other)); } prev=row; }
    prev[b.len()]
}

fn script(shell: &str) -> Option<&'static str> {
    match shell { "bash" => Some(BASH), "zsh" => Some(ZSH), "fish" => Some(FISH), "powershell"|"pwsh" => Some(POWERSHELL), _ => None }
}
const BASH: &str = r#"_bro_complete() {
  local item; COMPREPLY=()
  while IFS= read -r item; do [[ -n "$item" ]] && COMPREPLY+=("$item"); done < <(bro __complete "$COMP_LINE" "$COMP_POINT")
}
complete -o filenames -F _bro_complete bro
"#;
const ZSH: &str = r#"_bro_complete() {
  local -a items
  items=("${(@f)$(bro __complete "$BUFFER" "$CURSOR")}")
  _describe 'bro suggestions' items
}
compdef _bro_complete bro
"#;
const FISH: &str = r#"function __bro_complete
  set -l line (commandline -cp)
  bro __complete "$line" (string length -- "$line")
end
complete -c bro -f -a '(__bro_complete)'
"#;
const POWERSHELL: &str = r#"Register-ArgumentCompleter -Native -CommandName bro -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $line = $commandAst.ToString()
    bro __complete $line $cursorPosition | ForEach-Object {
        [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn prefix_and_typo_completion_work() { assert!(complete("bro cop",7).contains(&"copy".into())); assert!(complete("bro copu",8).contains(&"copy".into())); }
    #[test] fn completes_global_flags_before_a_command_and_shell_names() {
        assert!(complete("bro --", 6).contains(&"--force".to_owned()));
        assert!(complete("bro completions ", 16).contains(&"bash".to_owned()));
    }
    #[test] fn nested_commands_and_where_values_complete() { assert!(complete("bro create ",11).contains(&"file".into())); assert!(complete("bro list . where ",18).contains(&"type".into())); assert!(complete("bro list . where type = ",25).contains(&"file".into())); }
    #[test] fn completes_where_name_values_and_extensions() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("Cargo.toml"), "package").unwrap();
        fs::write(temp.path().join("Cache.md"), "notes").unwrap();
        let prefix = format!("{}/C", temp.path().display());
        let contains = format!("bro list . where name contains {prefix}");
        assert!(complete(&contains, contains.len()).iter().any(|value| value.ends_with("Cargo.toml")));
        let equals = format!("bro list . where name = {prefix}");
        assert!(complete(&equals, equals.len()).iter().any(|value| value.ends_with("Cargo.toml")));
        for extension in ["rs","ts","js","json","md","toml"] {
            assert!(complete("bro list . where extension = ", 29).contains(&extension.to_owned()));
        }
    }
    #[test] fn pipeline_completion_understands_copy_to() { assert!(complete("bro list . where type = file and ",35).contains(&"copy".into())); assert!(complete("bro list . where type = file and copy ",41).contains(&"to".into())); }
    #[test] fn tokenizes_quotes_and_escaped_spaces() { let (words,current,_) = tokenize("bro write file 'hello world'"); assert_eq!(words,vec!["bro".to_owned(),"write".to_owned(),"file".to_owned()]); assert_eq!(current,"hello world"); }
    #[test] fn scripts_exist_for_supported_shells() {
        for shell in ["bash","zsh","fish","powershell"] { assert!(script(shell).is_some()); }
        assert!(script("unknown").is_none());
        assert!(script("bash").unwrap().contains("COMP_POINT"));
        assert!(script("zsh").unwrap().contains("$CURSOR"));
        assert!(script("fish").unwrap().contains("commandline"));
        assert!(script("powershell").unwrap().contains("Register-ArgumentCompleter"));
    }

    #[test] fn offers_every_pipeline_action_and_global_option() {
        let actions = complete("bro list . and ", 15);
        for action in ["where","copy","move","delete","create","write","take","skip","reverse","sort"] {
            assert!(actions.contains(&action.to_owned()), "missing pipeline action: {action}");
        }
        let flags = complete("bro list . --", 14);
        for flag in ["--force","--recursive","--verbose","--quiet","--json","--dry-run","--exclude","--cwd","--config"] {
            assert!(flags.contains(&flag.to_owned()), "missing global flag: {flag}");
        }
    }

    #[test] fn offers_command_specific_flags_and_pipeline_keywords() {
        assert!(complete("bro copy --", 11).contains(&"--to".to_owned()));
        assert!(complete("bro find --", 11).contains(&"--auto".to_owned()));
        assert!(complete("bro write --", 12).contains(&"--content".to_owned()));
        assert!(complete("bro list . where type = file and copy ", 38).contains(&"to".to_owned()));
    }

    #[test] fn fuzzy_matching_ranks_exact_prefix_before_typo_matches() {
        let values = rank(vec!["copy".into(),"config".into(),"move".into()], "co");
        assert_eq!(values.first().map(String::as_str), Some("config"));
        assert!(rank(vec!["copy".into(),"move".into()], "copu").contains(&"copy".to_owned()));
    }

    #[test] fn filesystem_completion_marks_directories_and_filters_prefix() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("alpha.txt"), "x").unwrap();
        fs::write(temp.path().join("beta.txt"), "x").unwrap();
        fs::create_dir(temp.path().join("assets")).unwrap();
        let current = format!("{}/a", temp.path().display());
        let values = paths(&current);
        assert_eq!(values.len(), 2);
        assert!(values.iter().any(|value| value.ends_with("alpha.txt")));
        assert!(values.iter().any(|value| value.ends_with("assets/")));
    }
}
