//! PC Agent: things Claude can *propose* and the user approves.
//!
//! Claude's action tools (`propose_*`) never change anything. They check the request, work out the
//! exact steps and save a proposal (one JSON file per action in `<data>\agent\actions`). The chat
//! shows it as a card; only when the user presses Approve does Cartographer itself run the steps,
//! logging each one. Claude never gets a shell or file access.
//!
//! Actions so far:
//! - **new_project**: folder under Projects (or a category folder), README + .gitignore, git init with a
//!   first commit, a PRIVATE GitHub repo via the GitHub CLI, open in the editor. Undo = folder to the
//!   Recycle Bin (only while it's untouched; the GitHub repo is left for the user to delete).
//! - **push_repos**: commit work in progress (screened for secrets and files GitHub refuses),
//!   create private repos for repos with no GitHub link (someone else's origin becomes `upstream`),
//!   push.
//!
//! The handbook (`<data>\agent\handbook.md`) is the user's own description of how the PC is
//! organized; it goes into every conversation.

use crate::helper::data_dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const NO_WINDOW: u32 = 0x0800_0000;
/// GitHub refuses files over 100 MB.
const MAX_FILE: u64 = 95 * 1024 * 1024;

static LOCK: Mutex<()> = Mutex::new(());
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static LOGIN: Mutex<Option<String>> = Mutex::new(None);

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct StepLog {
    pub text: String,
    pub ok: bool,
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Link {
    pub label: String,
    pub url: Option<String>,
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Proposal {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub created: i64,
    pub params: Value,
    pub plan: Vec<String>,
    pub warnings: Vec<String>,
    /// pending | running | done | failed | dismissed | undone
    pub status: String,
    pub steps: Vec<StepLog>,
    pub result: Option<String>,
    pub links: Vec<Link>,
    pub can_undo: bool,
    pub finished: Option<i64>,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

// ---------------------------------------------------------------- storage

fn agent_dir() -> PathBuf {
    data_dir().join("agent")
}
fn actions_dir() -> PathBuf {
    agent_dir().join("actions")
}
pub fn handbook_path() -> PathBuf {
    agent_dir().join("handbook.md")
}

fn save(p: &Proposal) -> Result<(), String> {
    std::fs::create_dir_all(actions_dir()).map_err(|e| e.to_string())?;
    let f = actions_dir().join(format!("{}.json", p.id));
    let tmp = f.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
}

fn load(id: &str) -> Result<Proposal, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("bad action id".into());
    }
    let b = std::fs::read(actions_dir().join(format!("{id}.json"))).map_err(|_| "That action no longer exists.".to_string())?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

/// Most recent actions first.
pub fn list() -> Vec<Proposal> {
    let mut v: Vec<Proposal> = std::fs::read_dir(actions_dir())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "json").unwrap_or(false))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect();
    v.sort_by(|a, b| b.created.cmp(&a.created).then(b.id.cmp(&a.id)));
    v.truncate(60);
    v
}

/// What happened since Claude's last answer (approvals, results), for the next question.
pub fn take_notes() -> Vec<String> {
    NOTES.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default()
}
fn note(s: String) {
    if let Ok(mut n) = NOTES.lock() {
        n.push(s);
    }
}
/// Put a note back when the question it rode along with failed.
pub fn requeue_note(s: String) {
    note(s);
}

// ---------------------------------------------------------------- handbook

const DEFAULT_HANDBOOK: &str = r#"# PC handbook

How this PC is organized, for Cartographer's agent. Edit it any time; the agent reads it at the start of every conversation.

## Folders
- **Projects:** `C:\Users\jacka\Documents\Projects`. Never rename or move this folder (Claude Code histories, Python venvs and autostart entries depend on the path). Mostly one flat list of projects; a few category folders (like `Roblox` and `Computer`) group related projects.
- **School:** `Documents\School`: College Applications, High School, Past Classes\<class code>, Spring 2027 (one folder per class), Textbooks.
- **Work:** `Documents\Work`: Northstar Business Systems, Upstate Drone Services.
- **Personal:** `Documents\Personal`: Finance, Health, IDs & Records, Vehicles, Housing, Organizations, Reference.
- **Downloads** is the inbox: things land there and get filed into the folders above.
- **Media (E:):** `E:\Media\Photos` and `E:\Media\Videos` sorted as `YYYY\YYYY-MM-DD Event`; `E:\Media\Recordings` (OBS); `E:\Media\Editing` (DaVinci Resolve); `E:\Media\_Import` for phone / camera / SD card imports.
- **Archive:** `E:\Archive`: old projects as verified zips (Cartographer's Cleanup tab makes these).
- **Desktop:** kept nearly empty. A few files with passwords and keys stay on the Desktop on purpose: never move, open, upload or repeat what's in them.

## Backups and sync
- **D: (Seagate)** holds backups and a system image of C:.
- **Google Drive** (G:, personal account only): `G:\My Drive\PC Backup` mirrors Projects, School, Work and Personal (without .git, builds and venvs). No photos or videos on Google Drive.
- **Projects move between this PC and the Mac only through GitHub.** Every project should have a private GitHub repo (account JackNathan05).
- A Synology NAS is coming. Until then School / Work / Personal don't sync between machines.

## Rules
- GitHub repos are private unless I say public.
- Never commit `.env` files, keys or tokens. A `.env.example` with empty values is fine.
- Prefer reversible actions: Recycle Bin, never permanent delete.
- NanoClaw (WSL Ubuntu-24.04, its keepalive task, ports 9223 / 2200 / 22) is intentional: leave it alone.
- Don't change Windows or security settings.
"#;

pub fn handbook() -> String {
    match std::fs::read_to_string(handbook_path()) {
        Ok(t) if !t.trim().is_empty() => t,
        _ => {
            let _ = std::fs::create_dir_all(agent_dir());
            let _ = std::fs::write(handbook_path(), DEFAULT_HANDBOOK);
            DEFAULT_HANDBOOK.to_string()
        }
    }
}

pub fn save_handbook(text: &str) -> Result<(), String> {
    if text.len() > 40_000 {
        return Err("The handbook is too long (keep it under 40,000 characters).".into());
    }
    std::fs::create_dir_all(agent_dir()).map_err(|e| e.to_string())?;
    let tmp = handbook_path().with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, handbook_path()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- running programs

fn run(exe: &Path, args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut c = Command::new(exe);
    c.args(args).creation_flags(NO_WINDOW).env("GIT_TERMINAL_PROMPT", "0").env("GH_PROMPT_DISABLED", "1");
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let o = c.output().map_err(|e| format!("couldn't run {}: {e}", exe.display()))?;
    let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
    if o.status.success() {
        Ok(out)
    } else {
        Err(if err.is_empty() { out } else { err })
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let d = dir.to_string_lossy().to_string();
    let mut a: Vec<&str> = vec!["-C", &d, "-c", "core.quotepath=false"];
    a.extend_from_slice(args);
    run(Path::new("git"), &a, None)
}

pub fn gh_path() -> Option<PathBuf> {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    for p in [PathBuf::from(&pf).join(r"GitHub CLI\gh.exe"), PathBuf::from(&local).join(r"Programs\GitHub CLI\gh.exe")] {
        if p.exists() {
            return Some(p);
        }
    }
    let out = Command::new("where.exe").arg("gh").creation_flags(NO_WINDOW).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().map(|l| PathBuf::from(l.trim())).find(|p| p.exists())
}

fn gh(args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let exe = gh_path().ok_or("The GitHub CLI isn't installed.")?;
    run(&exe, args, cwd)
}

/// The GitHub account the CLI is signed in to (cached once known).
pub fn gh_login() -> Option<String> {
    if let Some(l) = LOGIN.lock().ok().and_then(|l| l.clone()) {
        return Some(l);
    }
    let l = gh(&["api", "user", "--jq", ".login"], None).ok()?.trim().to_string();
    if l.is_empty() {
        return None;
    }
    if let Ok(mut c) = LOGIN.lock() {
        *c = Some(l.clone());
    }
    Some(l)
}

#[derive(Serialize)]
pub struct GhStatus {
    pub installed: bool,
    pub login: Option<String>,
}

pub fn gh_status() -> GhStatus {
    let installed = gh_path().is_some();
    GhStatus { installed, login: if installed { gh_login() } else { None } }
}

fn gh_repo_exists(repo: &str) -> bool {
    gh(&["repo", "view", repo, "--json", "name"], None).is_ok()
}

// ---------------------------------------------------------------- places and names

pub fn projects_root() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(r"Documents\Projects")
}

fn is_repo(p: &Path) -> bool {
    p.join(".git").exists()
}

fn subdirs(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| !p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(true))
        .collect();
    v.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    v
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// A folder that is a project itself (its own build files / README), even without .git.
fn looks_like_project(p: &Path) -> bool {
    [
        "package.json", "Cargo.toml", "pyproject.toml", "requirements.txt", "setup.py", "go.mod", "pom.xml",
        "build.gradle", "default.project.json", "README.md", "node_modules", ".venv", "venv", "src",
    ]
    .iter()
    .any(|m| p.join(m).exists())
}

/// Folders directly inside Projects that group projects: not a project themselves (no .git, no
/// build files or README) and at least one repo inside.
fn categories() -> Vec<(PathBuf, Vec<String>)> {
    subdirs(&projects_root())
        .into_iter()
        .filter(|c| !is_repo(c) && !looks_like_project(c))
        .filter_map(|c| {
            let kids = subdirs(&c);
            kids.iter().any(|k| is_repo(k)).then(|| (c.clone(), kids.iter().map(|k| name_of(k)).collect()))
        })
        .collect()
}

pub fn locations() -> Value {
    let root = projects_root();
    let cats = categories();
    let loose = subdirs(&root).len().saturating_sub(cats.len());
    let gs = gh_status();
    json!({
        "projects_folder": root.to_string_lossy(),
        "category_folders": cats.iter().map(|(p, kids)| json!({ "name": name_of(p), "path": p.to_string_lossy(), "projects": kids })).collect::<Vec<_>>(),
        "projects_directly_in_projects_folder": loose,
        "github_cli": { "installed": gs.installed, "signed_in_as": gs.login },
    })
}

fn check_name(n: &str) -> Result<String, String> {
    let n = n.trim();
    if n.is_empty() {
        return Err("The project needs a name.".into());
    }
    if n.chars().count() > 80 {
        return Err("That name is too long (80 characters max).".into());
    }
    if n.chars().any(|c| "\\/:*?\"<>|".contains(c) || c.is_control()) {
        return Err("Folder names can't contain \\ / : * ? \" < > |".into());
    }
    if n.ends_with('.') || n.starts_with('.') {
        return Err("Folder names can't start or end with a dot.".into());
    }
    let stem = n.split('.').next().unwrap_or("").trim().to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(format!("\"{n}\" is a name Windows reserves."));
    }
    Ok(n.to_string())
}

/// GitHub repo name: spaces become dashes, only letters, digits, - _ . kept.
fn slug(n: &str) -> String {
    let mut s = String::new();
    for c in n.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' {
            s.push(c);
        } else if c.is_whitespace() && !s.ends_with('-') {
            s.push('-');
        }
    }
    let s = s.trim_matches(|c| c == '-' || c == '.').to_string();
    if s.is_empty() { "project".into() } else { s }
}

fn under(p: &Path, root: &Path) -> bool {
    let a = p.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
    let b = root.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
    a == b || a.starts_with(&format!("{b}\\"))
}

fn check_location(loc: &str) -> Result<PathBuf, String> {
    let root = projects_root();
    let l = loc.trim().trim_end_matches('\\');
    let p = if l.is_empty() {
        root.clone()
    } else if Path::new(l).is_absolute() {
        PathBuf::from(l)
    } else {
        root.join(l)
    };
    if p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err("The location can't contain \"..\".".into());
    }
    if !under(&p, &root) {
        return Err(format!("New projects go inside {} (or one of its category folders), not {}.", root.display(), p.display()));
    }
    if p.exists() && !p.is_dir() {
        return Err(format!("{} is a file, not a folder.", p.display()));
    }
    if p != root && is_repo(&p) {
        return Err(format!("{} is itself a project. Pick the Projects folder or a category folder.", p.display()));
    }
    Ok(p)
}

// ---------------------------------------------------------------- templates

const TEMPLATES: &[(&str, &str, &str)] = &[
    ("blank", "basic", ""),
    ("python", "Python", "__pycache__/\n*.py[cod]\n.venv/\nvenv/\n.pytest_cache/\n.mypy_cache/\n.ipynb_checkpoints/\n*.egg-info/\ndist/\nbuild/\n"),
    ("node", "Node.js", "node_modules/\ndist/\nbuild/\ncoverage/\n*.log\n"),
    ("nextjs", "Next.js", "node_modules/\n.next/\nout/\nbuild/\ncoverage/\n*.log\n*.tsbuildinfo\nnext-env.d.ts\n.vercel/\n"),
    ("rust", "Rust", "target/\n"),
    ("tauri", "Tauri", "node_modules/\ndist/\nsrc-tauri/target/\nsrc-tauri/gen/\n*.log\n"),
    ("roblox", "Roblox / Rojo", "Packages/\nServerPackages/\nDevPackages/\n*.rbxl.lock\n*.rbxlx.lock\nsourcemap.json\n"),
];

const GITIGNORE_COMMON: &str = "# Secrets: never commit these\n.env\n.env.*\n!.env.example\n*.pem\n*.key\n.claude/settings.local.json\n\n# OS / editor\nThumbs.db\ndesktop.ini\n.DS_Store\n";

fn template(id: &str) -> Option<(&'static str, String)> {
    TEMPLATES.iter().find(|t| t.0 == id).map(|t| {
        let extra = if t.2.is_empty() { String::new() } else { format!("\n# {}\n{}", t.1, t.2) };
        (t.1, format!("{GITIGNORE_COMMON}{extra}"))
    })
}

// ---------------------------------------------------------------- secrets / size screening

fn secret_name(base: &str) -> bool {
    let b = base.to_lowercase();
    if b == ".env" || (b.starts_with(".env.") && !matches!(b.as_str(), ".env.example" | ".env.sample" | ".env.template")) {
        return true;
    }
    [".pem", ".key", ".pfx", ".p12", ".keystore", ".jks"].iter().any(|e| b.ends_with(e))
        || b.starts_with("id_rsa")
        || b.starts_with("id_ed25519")
        || b == "settings.local.json"
        || (b.starts_with("credentials") && b.ends_with(".json"))
        || b.starts_with("service-account")
        || b.starts_with("service_account")
}

fn has_token(t: &str) -> bool {
    for pre in ["sk-ant-", "sk-proj-", "ghp_", "gho_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "AKIA", "AIza"] {
        let mut i = 0;
        while let Some(k) = t[i..].find(pre) {
            let s = i + k + pre.len();
            let n = t[s..].bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-').count();
            if n >= 16 {
                return true;
            }
            i = s;
        }
    }
    t.contains("-----BEGIN") && t.contains("PRIVATE KEY-----")
}

/// Files `git add -A` would pick up: refuse secrets files, anything that looks like it holds a
/// key, and files GitHub would reject for size.
fn screen(repo: &Path) -> Result<(), String> {
    let out = git(repo, &["ls-files", "-mo", "--exclude-standard", "-z"])?;
    for f in out.split('\0').filter(|f| !f.is_empty()) {
        let p = repo.join(f);
        let Ok(md) = std::fs::metadata(&p) else { continue }; // deleted files
        if !md.is_file() {
            continue;
        }
        if secret_name(&name_of(&p)) {
            return Err(format!("{f} looks like a secrets file (add it to .gitignore first)"));
        }
        if md.len() > MAX_FILE {
            return Err(format!("{f} is {} MB and GitHub refuses files over 100 MB", md.len() / 1_048_576));
        }
        if md.len() < 2_000_000 {
            if let Ok(b) = std::fs::read(&p) {
                if !b[..b.len().min(8000)].contains(&0) && has_token(&String::from_utf8_lossy(&b)) {
                    return Err(format!("{f} seems to contain a key or token"));
                }
            }
        }
    }
    Ok(())
}

/// Files already committed that GitHub would reject (checked before creating a repo).
fn big_committed(repo: &Path) -> Option<String> {
    let out = git(repo, &["ls-tree", "-r", "-l", "HEAD"]).ok()?;
    out.lines().find_map(|l| {
        let (meta, path) = l.split_once('\t')?;
        let size: u64 = meta.split_whitespace().nth(3)?.parse().ok()?;
        (size > MAX_FILE).then(|| format!("{path} ({} MB) is committed and GitHub refuses files over 100 MB", size / 1_048_576))
    })
}

// ---------------------------------------------------------------- tools for Claude

fn obj(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

pub fn specs() -> Vec<Value> {
    vec![
        json!({
            "name": "project_locations",
            "description": "Where a new project can go: the Projects folder, its category folders (folders that group related projects, with the projects inside each), how many projects sit directly in Projects, and whether the GitHub CLI is installed and signed in. Call this before proposing a new project.",
            "input_schema": obj(json!({}), &[]),
        }),
        json!({
            "name": "propose_new_project",
            "description": "Propose creating a new project. This only puts an approval card in the chat; nothing happens until the user presses Approve. On approval Cartographer creates <location>\\<name>, adds README.md and a .gitignore for the template (always ignoring .env files and keys), runs git init with a first commit on main, creates a PRIVATE GitHub repo with the same name (spaces become dashes) and pushes, then opens the folder in the code editor. Fails if the folder or the GitHub repo already exists.",
            "input_schema": obj(json!({
                "name": { "type": "string", "description": "Folder name exactly as the user wants it, e.g. \"Trailhead\"" },
                "location": { "type": "string", "description": "Full path of the parent folder: the Projects folder or one of its category folders from project_locations. A new category folder directly inside Projects is fine if the user asked for one." },
                "template": { "type": "string", "enum": ["blank", "python", "node", "nextjs", "rust", "tauri", "roblox"], "description": "Which .gitignore to start with; blank when unknown" },
                "description": { "type": "string", "description": "Optional one-line description for the README and GitHub" },
                "github": { "type": "boolean", "description": "Create a private GitHub repo and push (default true)" },
                "open_editor": { "type": "boolean", "description": "Open in VS Code / Cursor when done (default true)" }
            }), &["name", "location", "template"]),
        }),
        json!({
            "name": "propose_push_repos",
            "description": "Propose getting projects onto GitHub. For each repo: optionally commit uncommitted work as \"Save work in progress\" (skipped for a repo if that would commit .env / key files, text that looks like a token, or files over 95 MB), create a PRIVATE GitHub repo when it has no GitHub link (if origin is someone else's repo, origin is renamed to upstream first), then push the current branch. Use the projects tool first to find repos with no remote, unpushed commits or uncommitted changes. This only puts an approval card in the chat; nothing happens until the user presses Approve.",
            "input_schema": obj(json!({
                "repos": { "type": "array", "items": { "type": "string" }, "description": "Full paths of the repo folders" },
                "commit_uncommitted": { "type": "boolean", "description": "Commit uncommitted changes first. Ask the user if it's unclear whether they want that." }
            }), &["repos", "commit_uncommitted"]),
        }),
        json!({
            "name": "recent_actions",
            "description": "Actions proposed in Cartographer and what happened to them (waiting, done, failed, dismissed, undone), newest first.",
            "input_schema": obj(json!({}), &[]),
        }),
    ]
}

pub fn is_tool(name: &str) -> bool {
    matches!(name, "project_locations" | "propose_new_project" | "propose_push_repos" | "recent_actions")
}

pub fn tool(name: &str, input: &Value) -> Result<Value, String> {
    match name {
        "project_locations" => Ok(locations()),
        "recent_actions" => Ok(json!(list().iter().take(15).map(|p| json!({
            "id": p.id, "action": p.title, "status": match p.status.as_str() { "pending" => "waiting for approval", s => s },
            "result": p.result, "proposed": crate::ask_tools::day(p.created),
        })).collect::<Vec<_>>())),
        "propose_new_project" => {
            let params = json!({
                "name": input["name"], "location": input["location"], "template": input["template"],
                "description": input["description"].as_str().unwrap_or(""),
                "github": input["github"].as_bool().unwrap_or(true),
                "open_editor": input["open_editor"].as_bool().unwrap_or(true),
            });
            let (title, plan, warnings, params) = plan_new_project(&params)?;
            propose("new_project", title, params, plan, warnings)
        }
        "propose_push_repos" => {
            let repos: Vec<String> = input["repos"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
            if repos.is_empty() {
                return Err("No repos given.".into());
            }
            if repos.len() > 30 {
                return Err("At most 30 repos at a time.".into());
            }
            let params = json!({ "repos": repos, "commit_uncommitted": input["commit_uncommitted"].as_bool().unwrap_or(false) });
            let (title, plan, warnings) = plan_push(&params)?;
            propose("push_repos", title, params, plan, warnings)
        }
        other => Err(format!("unknown tool {other}")),
    }
}

fn propose(kind: &str, title: String, params: Value, plan: Vec<String>, warnings: Vec<String>) -> Result<Value, String> {
    let _g = LOCK.lock();
    // the same request again within 10 minutes reuses the waiting card
    let existing = list().into_iter().find(|p| p.status == "pending" && p.kind == kind && p.params == params && now() - p.created < 600);
    let p = match existing {
        Some(p) => p,
        None => {
            let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let p = Proposal {
                id: format!("{}-{:x}", kind.replace('_', "-"), t),
                kind: kind.into(),
                title,
                created: now(),
                params,
                plan,
                warnings,
                status: "pending".into(),
                ..Default::default()
            };
            save(&p)?;
            p
        }
    };
    Ok(json!({
        "proposal_id": p.id,
        "card": p.title,
        "steps": p.plan,
        "warnings": p.warnings,
        "status": "Waiting for the user to press Approve on the card in the chat. Nothing has been done yet; don't say it's done.",
    }))
}

// ---------------------------------------------------------------- new project

fn plan_new_project(params: &Value) -> Result<(String, Vec<String>, Vec<String>, Value), String> {
    let name = check_name(params["name"].as_str().unwrap_or(""))?;
    let loc = check_location(params["location"].as_str().unwrap_or(""))?;
    let tid = params["template"].as_str().unwrap_or("blank");
    let (tlabel, _) = template(tid).ok_or_else(|| format!("Unknown template {tid}"))?;
    let folder = loc.join(&name);
    if folder.exists() {
        return Err(format!("{} already exists.", folder.display()));
    }
    let github = params["github"].as_bool().unwrap_or(true);
    let open_editor = params["open_editor"].as_bool().unwrap_or(true);
    let desc = params["description"].as_str().unwrap_or("").trim().to_string();

    let mut plan = Vec::new();
    let mut warnings = Vec::new();
    if !loc.exists() {
        plan.push(format!("Create the new category folder {}", loc.display()));
    }
    plan.push(format!("Create the folder {}", folder.display()));
    plan.push(format!("Add README.md and a {tlabel} .gitignore (it ignores .env files and keys)"));
    plan.push("Start git on branch main and make the first commit".into());
    let mut repo = Value::Null;
    if github {
        if gh_path().is_none() {
            return Err("The GitHub CLI isn't installed, so I can't create the repo. Propose it with github=false, or ask the user to install it (winget install GitHub.cli).".into());
        }
        let login = gh_login().ok_or("The GitHub CLI isn't signed in. Ask the user to run `gh auth login` once in a terminal, or propose it with github=false.")?;
        let r = format!("{login}/{}", slug(&name));
        if gh_repo_exists(&r) {
            return Err(format!("github.com/{r} already exists. Pick another name."));
        }
        plan.push(format!("Create the private GitHub repo {r} and push"));
        repo = json!(r);
    } else {
        warnings.push("No GitHub repo: it will only be on this PC (and its backups).".into());
    }
    if open_editor {
        match crate::projects::editor_path() {
            Some((ed, _)) => plan.push(format!("Open it in {ed}")),
            None => warnings.push("No code editor found to open it in.".into()),
        }
    }
    let title = format!("New project: {name}");
    let params = json!({
        "name": name, "location": loc.to_string_lossy(), "folder": folder.to_string_lossy(), "template": tid,
        "description": desc, "github": github, "open_editor": open_editor, "repo": repo,
    });
    Ok((title, plan, warnings, params))
}

fn exec_new_project(p: &mut Proposal, emit: &dyn Fn(&Proposal)) -> Result<String, String> {
    // check again: things may have changed since the card was made
    let (_, _, _, params) = plan_new_project(&p.params)?;
    p.params = params.clone();
    let name = params["name"].as_str().unwrap_or("").to_string();
    let folder = PathBuf::from(params["folder"].as_str().unwrap_or(""));
    let (tlabel, gitignore) = template(params["template"].as_str().unwrap_or("blank")).unwrap_or(("basic", GITIGNORE_COMMON.into()));
    let desc = params["description"].as_str().unwrap_or("");

    step(p, emit, &format!("Created {}", folder.display()), std::fs::create_dir_all(&folder).map(|_| String::new()).map_err(|e| e.to_string()))?;
    p.can_undo = true;
    p.links.push(Link { label: "Open folder".into(), path: Some(folder.to_string_lossy().into()), url: None });
    let readme = if desc.is_empty() { format!("# {name}\n") } else { format!("# {name}\n\n{desc}\n") };
    let files = std::fs::write(folder.join("README.md"), readme)
        .and_then(|_| std::fs::write(folder.join(".gitignore"), gitignore))
        .map(|_| String::new())
        .map_err(|e| e.to_string());
    step(p, emit, &format!("Added README.md and a {tlabel} .gitignore"), files)?;
    let g = git(&folder, &["init", "-b", "main"])
        .and_then(|_| git(&folder, &["add", "-A"]))
        .and_then(|_| git(&folder, &["commit", "-m", &format!("Start {name}")]))
        .map(|_| String::new());
    step(p, emit, "Started git on main with the first commit", g)?;

    let mut summary = format!("Created {}", folder.display());
    if let Some(repo) = params["repo"].as_str() {
        let mut args = vec!["repo", "create", repo, "--private", "--source", ".", "--remote", "origin", "--push"];
        if !desc.is_empty() {
            args.extend_from_slice(&["--description", desc]);
        }
        let r = gh(&args, Some(&folder)).map(|_| String::new());
        if let Err(e) = step(p, emit, &format!("Created the private repo {repo} and pushed"), r) {
            return Err(format!("The folder and first commit are done, but creating the GitHub repo failed: {e}"));
        }
        p.links.push(Link { label: "GitHub".into(), url: Some(format!("https://github.com/{repo}")), path: None });
        summary.push_str(&format!(" with a private GitHub repo ({repo})"));
    }
    if params["open_editor"].as_bool().unwrap_or(false) {
        if let Some((ed, _)) = crate::projects::editor_path() {
            let r = crate::projects::open_in_editor(&folder.to_string_lossy()).map(|_| String::new());
            let _ = step(p, emit, &format!("Opened it in {ed}"), r); // not worth failing over
        }
    }
    Ok(summary + ".")
}

// ---------------------------------------------------------------- push repos

#[derive(Default)]
struct RepoPlan {
    path: PathBuf,
    name: String,
    branch: String,
    commit_files: usize,
    create: Option<String>,
    rename_origin: Option<String>,
    push: bool,
    set_upstream: bool,
    blocked: Option<String>,
    kept_local: usize,
}

fn github_repo_of(url: &str) -> Option<(String, String)> {
    let u = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let rest = u.split_once("github.com").map(|x| x.1)?;
    let rest = rest.trim_start_matches([':', '/']);
    let mut it = rest.split('/');
    Some((it.next()?.to_string(), it.next()?.to_string()))
}

fn plan_repo(path: &Path, commit: bool, login: Option<&str>) -> RepoPlan {
    let mut r = RepoPlan { path: path.to_path_buf(), name: name_of(path), ..Default::default() };
    let block = |mut r: RepoPlan, why: String| {
        r.blocked = Some(why);
        r
    };
    if !path.is_dir() {
        return block(r, "folder not found".into());
    }
    if !is_repo(path) {
        return block(r, "not a git repository".into());
    }
    r.branch = git(path, &["branch", "--show-current"]).unwrap_or_default();
    if r.branch.is_empty() {
        return block(r, "not on a branch (detached HEAD)".into());
    }
    let has_commits = git(path, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
    let dirty = git(path, &["status", "--porcelain", "-uall"]).map(|s| s.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0);
    if dirty > 0 {
        if commit {
            if let Err(e) = screen(path) {
                return block(r, e);
            }
            r.commit_files = dirty;
        } else {
            r.kept_local = dirty;
        }
    }
    if !has_commits && r.commit_files == 0 {
        return block(r, "no commits yet".into());
    }
    let origin = git(path, &["remote", "get-url", "origin"]).ok().filter(|s| !s.is_empty());
    let need_new = |r: &mut RepoPlan| -> Result<(), String> {
        let login = login.ok_or("the GitHub CLI isn't signed in (run `gh auth login`)")?;
        let repo = format!("{login}/{}", slug(&r.name));
        if gh_repo_exists(&repo) {
            return Err(format!("github.com/{repo} already exists; link it by hand"));
        }
        if has_commits {
            if let Some(b) = big_committed(path) {
                return Err(b);
            }
        }
        r.create = Some(repo);
        r.push = true;
        Ok(())
    };
    match origin {
        None => {
            if let Err(e) = need_new(&mut r) {
                return block(r, e);
            }
        }
        Some(url) => {
            let owner = github_repo_of(&url);
            let foreign = matches!((&owner, login), (Some((o, _)), Some(l)) if !o.eq_ignore_ascii_case(l));
            if foreign {
                if git(path, &["remote", "get-url", "upstream"]).is_ok() {
                    return block(r, "origin is someone else's repo and an upstream remote already exists; sort the remotes out by hand".into());
                }
                let (o, n) = owner.unwrap_or_default();
                r.rename_origin = Some(format!("{o}/{n}"));
                if let Err(e) = need_new(&mut r) {
                    return block(r, e);
                }
            } else {
                match git(path, &["rev-parse", "--abbrev-ref", "@{u}"]) {
                    Ok(_) => {
                        let ahead: usize = git(path, &["rev-list", "--count", "@{u}..HEAD"]).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
                        r.push = ahead > 0 || r.commit_files > 0;
                    }
                    Err(_) => {
                        r.push = true;
                        r.set_upstream = true;
                    }
                }
            }
        }
    }
    r
}

fn describe(r: &RepoPlan) -> String {
    if let Some(b) = &r.blocked {
        return format!("{}: skipped, {b}", r.name);
    }
    let mut parts = Vec::new();
    if r.commit_files > 0 {
        parts.push(format!("commit {} changed file{}", r.commit_files, if r.commit_files == 1 { "" } else { "s" }));
    }
    if let Some(o) = &r.rename_origin {
        parts.push(format!("rename origin ({o}) to upstream"));
    }
    if let Some(c) = &r.create {
        parts.push(format!("create the private repo {c}"));
    }
    if r.push {
        parts.push(format!("push {}", r.branch));
    }
    if parts.is_empty() {
        parts.push("already up to date".into());
    }
    let mut s = format!("{}: {}", r.name, parts.join(", "));
    if r.kept_local > 0 {
        s.push_str(&format!(" ({} uncommitted file{} stay local)", r.kept_local, if r.kept_local == 1 { "" } else { "s" }));
    }
    s
}

fn plan_push(params: &Value) -> Result<(String, Vec<String>, Vec<String>), String> {
    let commit = params["commit_uncommitted"].as_bool().unwrap_or(false);
    let login = gh_login();
    let plans: Vec<RepoPlan> = params["repos"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(|p| plan_repo(Path::new(p), commit, login.as_deref())).collect();
    let mut plan = Vec::new();
    let mut warnings = Vec::new();
    for r in &plans {
        if r.blocked.is_some() {
            warnings.push(describe(r));
        } else if r.push || r.commit_files > 0 || r.create.is_some() {
            plan.push(describe(r));
        }
    }
    if plan.is_empty() {
        let why = if warnings.is_empty() { "everything is already up to date".to_string() } else { warnings.join("; ") };
        return Err(format!("Nothing to push: {why}."));
    }
    let n = plan.len();
    let title = if n == 1 { format!("Push {} to GitHub", plans.iter().find(|r| r.blocked.is_none() && (r.push || r.create.is_some())).map(|r| r.name.clone()).unwrap_or_default()) } else { format!("Push {n} repos to GitHub") };
    Ok((title, plan, warnings))
}

fn exec_push(p: &mut Proposal, emit: &dyn Fn(&Proposal)) -> Result<String, String> {
    let commit = p.params["commit_uncommitted"].as_bool().unwrap_or(false);
    let login = gh_login();
    let paths: Vec<String> = p.params["repos"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let (mut ok, mut failed, mut skipped) = (0, 0, 0);
    for path in paths {
        let r = plan_repo(Path::new(&path), commit, login.as_deref());
        if r.blocked.is_some() {
            skipped += 1;
            let _ = step(p, emit, &describe(&r), Err(String::new()));
            continue;
        }
        if !r.push && r.commit_files == 0 && r.create.is_none() {
            continue;
        }
        let dir = r.path.clone();
        let res = (|| -> Result<(), String> {
            if r.commit_files > 0 {
                git(&dir, &["add", "-A"])?;
                git(&dir, &["commit", "-m", "Save work in progress"])?;
            }
            if r.rename_origin.is_some() {
                git(&dir, &["remote", "rename", "origin", "upstream"])?;
            }
            if let Some(repo) = &r.create {
                gh(&["repo", "create", repo, "--private", "--source", ".", "--remote", "origin", "--push"], Some(&dir))?;
            } else if r.set_upstream {
                git(&dir, &["push", "-u", "origin", &r.branch])?;
            } else if r.push {
                git(&dir, &["push"])?;
            }
            Ok(())
        })();
        let link = r.create.clone().map(|c| format!("https://github.com/{c}")).or_else(|| {
            git(&dir, &["remote", "get-url", "origin"]).ok().and_then(|u| github_repo_of(&u)).map(|(o, n)| format!("https://github.com/{o}/{n}"))
        });
        match step(p, emit, &describe(&r), res.map(|_| String::new())) {
            Ok(_) => {
                ok += 1;
                if let Some(u) = link {
                    p.links.push(Link { label: r.name.clone(), url: Some(u), path: None });
                }
            }
            Err(_) => failed += 1,
        }
    }
    let mut s = format!("Pushed {ok} repo{}", if ok == 1 { "" } else { "s" });
    if failed > 0 {
        s.push_str(&format!(", {failed} failed"));
    }
    if skipped > 0 {
        s.push_str(&format!(", {skipped} skipped"));
    }
    s.push('.');
    if ok == 0 { Err(s) } else { Ok(s) }
}

// ---------------------------------------------------------------- approve / dismiss / undo

fn step(p: &mut Proposal, emit: &dyn Fn(&Proposal), text: &str, r: Result<String, String>) -> Result<String, String> {
    let (ok, detail) = match &r {
        Ok(d) => (true, if d.is_empty() { None } else { Some(d.clone()) }),
        Err(e) => (false, if e.is_empty() { None } else { Some(e.lines().take(6).collect::<Vec<_>>().join("\n")) }),
    };
    p.steps.push(StepLog { text: text.into(), ok, detail });
    let _ = save(p);
    emit(p);
    r
}

pub fn approve(id: &str, emit: &dyn Fn(&Proposal)) -> Result<Proposal, String> {
    let mut p = {
        let _g = LOCK.lock();
        let mut p = load(id)?;
        if p.status != "pending" {
            return Err(format!("This action is already {}.", p.status));
        }
        p.status = "running".into();
        save(&p)?;
        p
    };
    emit(&p);
    let r = match p.kind.as_str() {
        "new_project" => exec_new_project(&mut p, emit),
        "push_repos" => exec_push(&mut p, emit),
        k => Err(format!("unknown action {k}")),
    };
    p.finished = Some(now());
    match r {
        Ok(s) => {
            p.status = "done".into();
            p.result = Some(s);
        }
        Err(e) => {
            p.status = "failed".into();
            p.result = Some(e);
        }
    }
    save(&p)?;
    emit(&p);
    note(format!("The user approved \"{}\"; it {}: {}", p.title, if p.status == "done" { "finished" } else { "failed" }, p.result.clone().unwrap_or_default()));
    Ok(p)
}

pub fn dismiss(id: &str) -> Result<Proposal, String> {
    let _g = LOCK.lock();
    let mut p = load(id)?;
    if p.status != "pending" {
        return Err(format!("This action is already {}.", p.status));
    }
    p.status = "dismissed".into();
    p.finished = Some(now());
    save(&p)?;
    note(format!("The user dismissed \"{}\" without running it.", p.title));
    Ok(p)
}

/// Change where a waiting new-project card will create the folder.
pub fn relocate(id: &str, location: &str) -> Result<Proposal, String> {
    let _g = LOCK.lock();
    let mut p = load(id)?;
    if p.status != "pending" || p.kind != "new_project" {
        return Err("Only a waiting new-project card can be moved.".into());
    }
    let mut params = p.params.clone();
    params["location"] = json!(location);
    let (title, plan, warnings, params) = plan_new_project(&params)?;
    p.title = title;
    p.plan = plan;
    p.warnings = warnings;
    p.params = params;
    save(&p)?;
    Ok(p)
}

pub fn undo(id: &str) -> Result<Proposal, String> {
    let _g = LOCK.lock();
    let mut p = load(id)?;
    if p.kind != "new_project" || !p.can_undo || !matches!(p.status.as_str(), "done" | "failed") {
        return Err("This action can't be undone.".into());
    }
    let folder = PathBuf::from(p.params["folder"].as_str().unwrap_or(""));
    if !under(&folder, &projects_root()) || folder == projects_root() {
        return Err("That folder isn't inside Projects; leaving it alone.".into());
    }
    if folder.exists() {
        if is_repo(&folder) {
            let dirty = git(&folder, &["status", "--porcelain", "-uall"]).map(|s| !s.trim().is_empty()).unwrap_or(true);
            let commits: usize = git(&folder, &["rev-list", "--count", "HEAD"]).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
            if dirty || commits > 1 {
                return Err(format!("You've already worked in {}, so Cartographer won't remove it. Delete it yourself if you're sure.", folder.display()));
            }
        } else if std::fs::read_dir(&folder).map(|d| d.count() > 2).unwrap_or(true) {
            return Err(format!("{} has more in it than Cartographer created, so it's staying.", folder.display()));
        }
        trash::delete(&folder).map_err(|e| format!("Windows wouldn't move it to the Recycle Bin: {e}"))?;
    }
    let mut msg = format!("Moved {} to the Recycle Bin.", folder.display());
    if let Some(repo) = p.params["repo"].as_str().filter(|_| p.links.iter().any(|l| l.label == "GitHub")) {
        msg.push_str(&format!(" The GitHub repo {repo} still exists: delete it on GitHub (Settings, bottom of the page) if you don't want it."));
        p.links.retain(|l| l.label == "GitHub");
        p.links.push(Link { label: "Repo settings".into(), url: Some(format!("https://github.com/{repo}/settings")), path: None });
    } else {
        p.links.clear();
    }
    p.status = "undone".into();
    p.can_undo = false;
    p.result = Some(msg.clone());
    save(&p)?;
    note(format!("The user undid \"{}\": {msg}", p.title));
    Ok(p)
}

/// `--agent-selftest out.txt`: exercises the checks that don't need GitHub.
pub fn selftest() -> String {
    let mut out = String::new();
    let mut check = |name: &str, ok: bool| out.push_str(&format!("{} {name}\n", if ok { "PASS" } else { "FAIL" }));
    check("name: plain", check_name("Trailhead").is_ok());
    check("name: spaces ok", check_name("Open Remote ID").is_ok());
    check("name: colon refused", check_name("a:b").is_err());
    check("name: reserved refused", check_name("con").is_err() && check_name("COM1").is_err());
    check("name: dot refused", check_name(".hidden").is_err());
    check("slug", slug("Motorsport redzone") == "Motorsport-redzone" && slug("  A  B ") == "A-B" && slug("!!!") == "project");
    check("location: root", check_location("").map(|p| p == projects_root()).unwrap_or(false));
    check("location: category name", check_location("Roblox").map(|p| p == projects_root().join("Roblox")).unwrap_or(false));
    check("location: outside refused", check_location(r"C:\Windows").is_err());
    check("location: dotdot refused", check_location(r"Roblox\..\..\..").is_err());
    check("location: inside a repo refused", check_location(r"Roblox\Summit").is_err() || !projects_root().join(r"Roblox\Summit\.git").exists());
    check("secret names", secret_name(".env") && secret_name(".env.local") && !secret_name(".env.example") && secret_name("id_rsa") && secret_name("server.pem") && !secret_name("main.rs"));
    check("tokens", has_token("key = sk-ant-api03-abcdefghijklmnopqrstuv") && !has_token("placeholder sk-ant-…") && has_token("AKIAABCDEFGHIJKLMNOP") && !has_token("AIza short"));
    check("github url", github_repo_of("https://github.com/frdel/agent-zero") == Some(("frdel".into(), "agent-zero".into())) && github_repo_of("git@github.com:a/b.git") == Some(("a".into(), "b".into())));
    check("templates", TEMPLATES.iter().all(|t| template(t.0).map(|x| x.1.contains(".env")).unwrap_or(false)));
    out
}
