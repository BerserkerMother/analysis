//! Telegram bot: text -> inbox/, Claude files it, you /ok or /undo. /ask queries notes.
//! Run with the notes repo as working directory.
use serde_json::{Value, json};
use std::{env, fs, path::Path, process::Command, thread, time::Duration};

/// A claude -p run: `tools` are loaded, `allowed` run without asking, `model` None = default.
struct Job {
    tools: &'static str,
    allowed: &'static str,
    model: Option<&'static str>,
}

/// Filing is mechanical: smaller model. Thinking (ask, amplification): default model.
const FILE_JOB: Job = Job { tools: "Read,Write,Edit,Glob,Grep,Bash", allowed: "Read,Write,Edit,Glob,Grep,Bash(mv:*),Bash(mkdir:*)", model: Some("sonnet") };
const ASK_JOB: Job = Job { tools: "Read,Glob,Grep", allowed: "Read,Glob,Grep", model: None };
const CATEGORIES: [&str; 4] = ["journal", "dreams", "imagination", "symbols"];

/// One question in a guided section. `amplify`: Claude offers parallels before asking.
struct Step {
    title: &'static str,
    ask: &'static str,
    amplify: bool,
}

/// /sleep: Jungian dream work. Another section = another const like this + a command.
const SLEEP: &[Step] = &[
    Step { title: "Dream", ask: "1/7 Record it now, before your mind edits it. Emotions, senses, lingering feelings. Fragments count.", amplify: false },
    Step { title: "Key images", ask: "2/7 What stands out? What carries the most energy or emotion? What image lingers?", amplify: false },
    Step { title: "Associations", ask: "3/7 For each key image: what does it mean to you? Memories, feelings, connections. Don't force it.", amplify: false },
    Step { title: "Resonates", ask: "4/7 Which parallel resonates most, and why?", amplify: true },
    Step { title: "Compensation", ask: "5/7 What's your waking attitude toward what this dream addresses? How is the dream correcting, complementing or opposing it? What have you been leaving out?", amplify: false },
    Step { title: "Both levels", ask: "6/7 Key figures: is it about the actual person? Then: what part of you does the figure represent? Which level carries more energy and surprise?", amplify: false },
    Step { title: "What it wants", ask: "7/7 What is the dream asking you to see, feel, acknowledge or do?", amplify: false },
];

/// /journal: title, then the text as is (empty step title = no section header).
const JOURNAL: &[Step] = &[Step { title: "", ask: "Write it.", amplify: false }];

// ponytail: in memory, a restart mid-session loses it; persist to a file if that bites
struct Session {
    hint: &'static str,
    steps: &'static [Step],
    title: Option<String>, // asked first; you name it, not Claude
    i: usize,
    out: String,
}

struct Bot {
    api: String,
    chat: String, // only this chat id is served
    session: Option<Session>,
}

impl Bot {
    fn call(&self, method: &str, params: Value) -> Result<Value, Box<dyn std::error::Error>> {
        let mut r: Value = ureq::post(&format!("{}{method}", self.api))
            .timeout(Duration::from_secs(70))
            .send_json(params)?
            .into_json()?;
        Ok(r["result"].take())
    }

    fn send(&self, text: &str) {
        for part in chunks(text, 4000) {
            if let Err(e) = self.call("sendMessage", json!({"chat_id": self.chat, "text": part})) {
                eprintln!("send: {e}");
            }
        }
    }

    fn buttons(&self, text: &str, rows: Vec<Vec<(String, String)>>) {
        let kb: Vec<Vec<Value>> = rows.into_iter().map(|r| r.into_iter().map(|(t, d)| json!({"text": t, "callback_data": d})).collect()).collect();
        if let Err(e) = self.call("sendMessage", json!({"chat_id": self.chat, "text": text, "reply_markup": {"inline_keyboard": kb}})) {
            eprintln!("send: {e}");
        }
    }

    /// Newest entries of a category as buttons. callback_data caps at 64 bytes, so it carries an index, not the name.
    // ponytail: newest 40 only, add paging when a category outgrows it
    fn category(&self, c: &str) {
        let list = entries(c);
        if list.is_empty() {
            return self.send(&format!("nothing in {c} yet"));
        }
        let rows = list.iter().enumerate().rev().take(40).map(|(i, n)| vec![(n.clone(), format!("f:{c}:{i}"))]).collect();
        self.buttons(&format!("{c} (newest first)"), rows);
    }

    fn callback(&mut self, id: &str, data: &str) {
        let _ = self.call("answerCallbackQuery", json!({"callback_query_id": id}));
        if let Some(c) = data.strip_prefix("c:").filter(|c| CATEGORIES.contains(c)) {
            return self.category(c);
        }
        let picked = data.strip_prefix("f:").and_then(|r| r.split_once(':')).filter(|(c, _)| CATEGORIES.contains(c));
        let Some((c, i)) = picked else { return };
        match i.parse::<usize>().ok().and_then(|i| entries(c).into_iter().nth(i)) {
            Some(n) => self.send(&fs::read_to_string(format!("{c}/{n}.md")).unwrap_or_else(|e| format!("{n}: {e}"))),
            None => self.send("list changed, /get again"),
        }
    }

    fn ask(&mut self) {
        let Some(s) = &self.session else { return };
        if s.title.is_none() {
            return self.send("Title?\n\n/skip /done /cancel");
        }
        let (steps, out) = (s.steps, s.out.clone());
        let step = &steps[s.i];
        if step.amplify {
            self.send("finding parallels...");
            let amp = claude(
                &format!("Jungian amplification. For the most charged images in this dream, give 3-5 mythological, cultural or religious parallels, 1-2 lines each. You may check symbols/ for my history with these images. No preamble.\n\n{out}"),
                &ASK_JOB,
            );
            if let Some(s) = self.session.as_mut() {
                s.out += &format!("## Amplification (Claude)\n\n{amp}\n\n");
            }
            self.send(&amp);
        }
        self.send(&format!("{}\n\n/skip /done /cancel", step.ask));
    }

    fn answer(&mut self, text: &str) {
        let Some(s) = self.session.as_mut() else { return };
        if s.title.is_none() {
            if text == "/done" {
                self.session = None;
                return self.send("nothing to save");
            }
            s.title = Some(if text == "/skip" { "untitled".into() } else { text.into() });
            return self.ask();
        }
        if text != "/done" {
            let a = if text == "/skip" { "—" } else { text };
            s.out += &match s.steps[s.i].title {
                "" => format!("{a}\n"),
                t => format!("## {t}\n\n{a}\n\n"),
            };
            s.i += 1;
        }
        if text == "/done" || s.i == s.steps.len() {
            let s = self.session.take().unwrap();
            self.save(s.hint, &s.title.unwrap(), s.out.trim_end());
        } else {
            self.ask();
        }
    }

    /// Filename comes from your title. Claude keeps it as is.
    fn save(&mut self, hint: &str, title: &str, body: &str) {
        let mut name = format!("{}_{}.md", sh(&["date", "+%y-%m-%d"]), slug(title));
        if ["inbox", "journal", "dreams", "imagination"].iter().any(|d| Path::new(d).join(&name).exists()) {
            name = name.replace(".md", &format!("_{}.md", sh(&["date", "+%H%M%S"])));
        }
        // title kept verbatim as a heading; the filename is only a slug of it
        let body = if body == title { body.to_string() } else { format!("# {title}\n\n{body}") };
        let text = if hint.is_empty() { format!("{body}\n") } else { format!("{hint}:\n{body}\n") };
        if let Err(e) = fs::write(format!("inbox/{name}"), text) {
            return self.send(&format!("save failed: {e}"));
        }
        commit("capture");
        self.handle("/process");
    }

    fn handle(&mut self, text: &str) {
        if text == "/cancel" {
            let msg = if self.session.take().is_some() { "cancelled, nothing saved" } else { "nothing to cancel" };
            return self.send(msg);
        }
        if self.session.is_some() && (!text.starts_with('/') || text == "/skip" || text == "/done") {
            return self.answer(text);
        }
        match text {
            "/sleep" => {
                self.session = Some(Session { hint: "dream", steps: SLEEP, title: None, i: 0, out: String::new() });
                self.ask();
            }
            "/journal" => {
                self.session = Some(Session { hint: "journal", steps: JOURNAL, title: None, i: 0, out: String::new() });
                self.ask();
            }
            "/ok" => {
                commit("processed");
                self.send("committed");
            }
            "/undo" => {
                // safe: every capture is committed before processing
                sh(&["git", "reset", "--hard", "-q"]);
                sh(&["git", "clean", "-fdq", "inbox", "journal", "dreams", "imagination", "symbols"]);
                self.send("reverted; entry still in inbox/");
            }
            "/diff" => {
                let d = sh(&["git", "diff"]);
                self.send(if d.is_empty() { "no changes" } else { &d });
            }
            "/process" => {
                if fs::read_dir("inbox").map_or(true, |mut d| d.next().is_none()) {
                    return self.send("inbox is empty");
                }
                self.send("filing...");
                self.send(&claude("Process inbox/ per the rules", &FILE_JOB));
                self.send(&format!("{}\n\n/ok /undo /diff", sh(&["git", "status", "--short"])));
            }
            t if t.starts_with("/get") => {
                let q = t[4..].trim();
                let (dirs, q): (&[&str], &str) = match q.split_once(' ').unwrap_or((q, "")) {
                    (c, rest) if CATEGORIES.contains(&c) => (std::slice::from_ref(CATEGORIES.iter().find(|x| **x == c).unwrap()), rest.trim()),
                    _ => (&CATEGORIES, q),
                };
                match (dirs, q) {
                    (_, "") if dirs.len() > 1 => {
                        let row = CATEGORIES.iter().map(|c| (c.to_string(), format!("c:{c}"))).collect();
                        self.buttons("Which category?", vec![row]);
                    }
                    ([c], "") => self.category(c),
                    _ => match find(Path::new("."), dirs, q).as_slice() {
                        [] => self.send("no match"),
                        [one] => self.send(&fs::read_to_string(one).unwrap_or_else(|e| format!("{one}: {e}"))),
                        many => self.send(&format!("{} matches, be more specific:\n{}", many.len(), many.join("\n"))),
                    },
                }
            }
            t if t.starts_with("/ask") => {
                let q = t[4..].trim();
                self.send(&claude(if q.is_empty() { "Summarize recent entries." } else { q }, &ASK_JOB));
            }
            t if !t.starts_with('/') => {
                let (hint, title, body) = split_title(t);
                self.save(hint, title, body);
            }
            _ => self.send("/sleep /ask <q> /process /diff /ok /undo"),
        }
    }
}

/// The only access control: a private chat with you, sent by you. Everything else is dropped silently.
fn mine(chat: &Value, from: &Value, me: &str) -> bool {
    let id = |v: &Value| v["id"].as_i64().map(|i| i.to_string());
    chat["type"] == "private" && id(chat).as_deref() == Some(me) && id(from).as_deref() == Some(me)
}

fn chunks(text: &str, n: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec!["(empty)".into()];
    }
    chars.chunks(n).map(|c| c.iter().collect()).collect()
}

/// First line is the title, optionally "dream:", "journal:" or "imagination:" first.
/// One-line message: title and body are the same.
fn split_title(text: &str) -> (&str, &str, &str) {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (hint, title) = match first.split_once(':') {
        Some((h, t)) if ["dream", "journal", "imagination"].contains(&h.trim()) => (h.trim(), t.trim()),
        _ => ("", first.trim()),
    };
    let body = if rest.trim().is_empty() { title } else { rest.trim() };
    (hint, title, body)
}

/// Filenames (no .md) in a category, sorted. Entries are date-prefixed, so = by date.
fn entries(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().trim_end_matches(".md").to_string())
        .collect();
    v.sort();
    v
}

/// Entry paths whose filename contains `q` (spaces match underscores), sorted. Exact name wins.
fn find(base: &Path, dirs: &[&str], q: &str) -> Vec<String> {
    let q = q.to_lowercase().replace(' ', "_");
    let all: Vec<(String, String)> = dirs
        .iter()
        .flat_map(|d| fs::read_dir(base.join(d)).into_iter().flatten().flatten())
        .map(|e| (e.file_name().to_string_lossy().trim_end_matches(".md").to_lowercase(), e.path().display().to_string()))
        .collect();
    if let Some((_, p)) = all.iter().find(|(n, _)| *n == q) {
        return vec![p.clone()];
    }
    let mut hits: Vec<String> = all.into_iter().filter(|(n, _)| n.contains(&q)).map(|(_, p)| p).collect();
    hits.sort();
    hits
}

/// Any run of non-alphanumerics (spaces, dashes, commas...) becomes one underscore.
fn slug(title: &str) -> String {
    let spaced: String = title.to_lowercase().chars().filter(|c| !matches!(c, '\'' | '’')).map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let s: String = spaced.split_whitespace().collect::<Vec<_>>().join("_").chars().take(60).collect();
    let s = s.trim_end_matches('_');
    if s.is_empty() { "untitled".into() } else { s.into() }
}

fn sh(cmd: &[&str]) -> String {
    match Command::new(cmd[0]).args(&cmd[1..]).output() {
        Ok(o) => format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
            .trim()
            .to_string(),
        Err(e) => format!("{}: {e}", cmd[0]),
    }
}

/// Runs claude lean (no MCP servers, no user plugins/hooks, only the job's tools) and
/// appends a usage line so token burn stays visible.
fn claude(prompt: &str, job: &Job) -> String {
    let mut cmd = Command::new("claude");
    cmd.args(["-p", prompt, "--output-format", "json", "--strict-mcp-config", "--setting-sources", "project"]);
    cmd.args(["--tools", job.tools, "--allowedTools", job.allowed]);
    if let Ok(rules) = env::var("DREAMBOT_RULES") {
        cmd.args(["--append-system-prompt-file", &rules]);
    }
    if let Some(m) = job.model {
        cmd.args(["--model", m]);
    }
    match cmd.output() {
        Ok(o) => match serde_json::from_slice::<Value>(&o.stdout) {
            Ok(v) => format!("{}\n\n— {}", v["result"].as_str().unwrap_or("(no result)"), usage(&v)),
            Err(_) => format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
        },
        Err(e) => format!("claude: {e}"),
    }
}

fn usage(v: &Value) -> String {
    let u = &v["usage"];
    let tokens: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"]
        .iter()
        .filter_map(|k| u[k].as_u64())
        .sum();
    let model = v["modelUsage"].as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default();
    format!("{model} · {}k tokens · ${:.2}", tokens / 1000, v["total_cost_usd"].as_f64().unwrap_or(0.0))
}

fn commit(msg: &str) {
    sh(&["git", "add", "-A"]);
    sh(&["git", "commit", "-qm", msg]);
}

fn main() {
    let (Ok(token), Ok(chat)) = (env::var("TG_TOKEN"), env::var("TG_CHAT")) else {
        eprintln!("set TG_TOKEN and TG_CHAT");
        std::process::exit(1);
    };
    let mut bot = Bot { api: format!("https://api.telegram.org/bot{token}/"), chat, session: None };
    let commands = [
        ("journal", "Write a journal entry (asks for a title)"),
        ("sleep", "Guided dream analysis (7 steps)"),
        ("get", "Pick a category, or /get dreams <part of name>"),
        ("ask", "Ask about your notes"),
        ("diff", "Show pending changes"),
        ("ok", "Commit pending changes"),
        ("undo", "Revert pending changes"),
        ("process", "File whatever is in inbox/"),
        ("skip", "Skip current step"),
        ("done", "Finish session and save"),
        ("cancel", "Abort session, save nothing"),
    ];
    let commands: Vec<_> = commands.iter().map(|(c, d)| json!({"command": c, "description": d})).collect();
    if let Err(e) = bot.call("setMyCommands", json!({"commands": commands})) {
        eprintln!("setMyCommands: {e}");
    }
    let mut offset = 0;
    loop {
        match bot.call("getUpdates", json!({"offset": offset, "timeout": 50})) {
            Ok(Value::Array(updates)) => {
                for u in updates {
                    offset = u["update_id"].as_i64().unwrap_or(offset) + 1;
                    let cq = &u["callback_query"];
                    if mine(&cq["message"]["chat"], &cq["from"], &bot.chat) {
                        bot.callback(cq["id"].as_str().unwrap_or_default(), cq["data"].as_str().unwrap_or_default());
                        continue;
                    }
                    let m = &u["message"];
                    if let (true, Some(text)) = (mine(&m["chat"], &m["from"], &bot.chat), m["text"].as_str()) {
                        bot.handle(text);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("poll: {e}"); // network blips: log and keep polling
                thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[test]
    fn chunks() {
        assert_eq!(super::chunks("", 4000), ["(empty)"]);
        let lens: Vec<_> = super::chunks(&"й".repeat(8001), 4000).iter().map(|c| c.chars().count()).collect();
        assert_eq!(lens, [4000, 4000, 1]);
    }

    #[test]
    fn sleep_session_steps() {
        // unreachable api: sends fail fast and are only logged
        let mut b = super::Bot { api: "http://127.0.0.1:9/".into(), chat: "1".into(), session: None };
        b.handle("/journal");
        assert_eq!(b.session.as_ref().unwrap().hint, "journal");
        b.handle("/sleep");
        b.handle("The red door");
        b.handle("in a house by the water");
        b.handle("/skip");
        b.handle("/diff"); // other commands still work mid-session, not taken as answers
        let s = b.session.as_ref().unwrap();
        assert_eq!(s.title.as_deref(), Some("The red door"));
        assert_eq!(s.i, 2);
        assert!(s.out.contains("## Dream\n\nin a house by the water") && s.out.contains("## Key images\n\n—"));
        b.handle("/cancel");
        assert!(b.session.is_none());
    }

    #[test]
    fn titles() {
        assert_eq!(super::split_title("dream: Red door\nI was in a hallway"), ("dream", "Red door", "I was in a hallway"));
        assert_eq!(super::split_title("Snow in Yerevan"), ("", "Snow in Yerevan", "Snow in Yerevan"));
        assert_eq!(super::split_title("Note: not a hint\nbody"), ("", "Note: not a hint", "body"));
        assert_eq!(super::slug("The Old Man's House!"), "the_old_mans_house");
        assert_eq!(super::slug("?!"), "untitled");
        assert_eq!(super::slug("Talk-with-dear-Tara,hope,excitement"), "talk_with_dear_tara_hope_excitement");
        assert_eq!(super::slug("a.b / c"), "a_b_c");
    }

    #[test]
    fn find() {
        let base = std::env::temp_dir().join("dreambot_find_test");
        let _ = fs::remove_dir_all(&base);
        for d in ["journal", "dreams", "symbols"] {
            fs::create_dir_all(base.join(d)).unwrap();
        }
        for f in ["journal/26-01-02_snow_day.md", "dreams/26-01-03_red_door.md", "symbols/door.md"] {
            fs::write(base.join(f), "x").unwrap();
        }
        assert_eq!(super::find(&base, &super::CATEGORIES, "doo").len(), 2);
        assert!(super::find(&base, &super::CATEGORIES, "Door")[0].ends_with("symbols/door.md")); // exact wins
        assert!(super::find(&base, &["journal"], "snow day")[0].ends_with("26-01-02_snow_day.md"));
        assert!(super::find(&base, &["dreams"], "snow").is_empty());
    }

    #[test]
    fn usage_line() {
        let v = serde_json::json!({"total_cost_usd": 0.0699, "usage": {"input_tokens": 2, "cache_creation_input_tokens": 16618, "cache_read_input_tokens": 16792, "output_tokens": 4}, "modelUsage": {"claude-sonnet-5": {}}});
        assert_eq!(super::usage(&v), "claude-sonnet-5 · 33k tokens · $0.07");
    }

    #[test]
    fn only_me() {
        use serde_json::json;
        let me = "42";
        assert!(super::mine(&json!({"id": 42, "type": "private"}), &json!({"id": 42}), me));
        assert!(!super::mine(&json!({"id": 7, "type": "private"}), &json!({"id": 7}), me)); // stranger
        assert!(!super::mine(&json!({"id": 42, "type": "group"}), &json!({"id": 9}), me)); // group with my id
        assert!(!super::mine(&json!({"id": 42, "type": "private"}), &json!({"id": 9}), me)); // someone else as sender
        assert!(!super::mine(&json!(null), &json!(null), me)); // missing fields
    }
}
