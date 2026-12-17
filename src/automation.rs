use serde_json::{json, Value};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub const HELP: &str = "anchor-runtime inspect|validate|preview|apply|export|session FILE_OR_DIR [--json JSON | --stdin] [--out NEW_PATH] [--dry-run]";
pub fn run(action: &str, args: impl Iterator<Item = String>) {
    let mut response =
        execute(action, args).unwrap_or_else(|err| json!({"ok":false,"error":err.to_string()}));
    response["schema"] = 1.into();
    let ok = response["ok"] == true;
    println!("{response}");
    if !ok {
        std::process::exit(2)
    }
}
fn absolute(s: &str) -> Result<PathBuf> {
    Ok(std::path::absolute(s)?)
}
fn execute(action: &str, mut args: impl Iterator<Item = String>) -> Result<Value> {
    let src = absolute(&args.next().ok_or(HELP)?)?;
    let mut request = json!({});
    let mut out = None;
    let mut dry = false;
    while let Some(option) = args.next() {
        match option.as_str() {
            "--json" => request = serde_json::from_str(&args.next().ok_or(HELP)?)?,
            "--stdin" => request = serde_json::from_reader(io::stdin().lock())?,
            "--out" => out = Some(absolute(&args.next().ok_or(HELP)?)?),
            "--dry-run" => dry = true,
            _ => return Err(HELP.into()),
        }
    }
    if !request.is_object() {
        return Err("expected a JSON object".into());
    }
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let live = action == "session";
    let dir = if live {
        if !src.join("active").is_file() {
            return Err("no active editor session".into());
        }
        src.clone()
    } else {
        env::temp_dir()
    };
    let base = dir.join(format!("anchor-{nonce}"));
    let input = base.with_extension("request");
    let output = base.with_extension("result");
    request["dry_run"] = dry.into();
    if !live {
        request["action"] = action.into();
        request["source"] = json!(src);
        request["out"] = json!(out);
    } else if out.is_some() {
        return Err("session outputs stay in memory".into());
    }
    let publish = !dry && matches!(action, "apply" | "preview");
    let mut pending = None;
    if publish {
        let path = out.as_ref().ok_or("expected --out NEW_PATH")?;
        if path.try_exists()? {
            return Err("output already exists".into());
        }
        let temp = path.with_file_name(format!(".anchor-{nonce}.tmp"));
        request["out"] = json!(temp);
        pending = Some((temp, path));
    }
    let staging = base.with_extension("tmp");
    let mut file = fs::File::create_new(&staging)?;
    file.write_all(&serde_json::to_vec(&request)?)?;
    drop(file);
    fs::rename(staging, &input)?;
    let result = if live {
        wait(&output)
    } else {
        worker(&input, &output, &request)
    };
    let _ = fs::remove_file(input);
    let _ = fs::remove_file(output);
    if let Some((temp, path)) = pending {
        let mut response = result?;
        if response["ok"] == true {
            // Publish only a fully verified file. A racing creator must win.
            let link = fs::hard_link(&temp, path);
            let _ = fs::remove_file(&temp);
            link?;
            response["path"] = json!(path);
        } else {
            let _ = fs::remove_file(&temp);
        }
        return Ok(response);
    }
    result
}
fn wait(output: &Path) -> Result<Value> {
    let start = Instant::now();
    while !output.exists() {
        if start.elapsed() > Duration::from_secs(15) {
            return Err("session timeout; inspect document before retry".into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Ok(serde_json::from_slice(&fs::read(output)?)?)
}
fn worker(input: &Path, output: &Path, r: &Value) -> Result<Value> {
    let editor = env::var_os("ANCHOR_EDITOR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../anchor-editor"));
    if !editor.join("editor/automation/worker.gd").is_file() {
        return Err("set ANCHOR_EDITOR to anchor-editor checkout".into());
    }
    let mut cmd = Command::new(env::var_os("GODOT").unwrap_or_else(|| "godot".into()));
    if r["dry_run"] == true
        || !(r["action"] == "preview"
            || (r["action"] == "export" && (r["png"] == true || r["sheet"] == true)))
    {
        cmd.arg("--headless");
    } else {
        cmd.args(["--minimized", "--audio-driver", "Dummy", "--disable-vsync"]);
    }
    let status = cmd
        .arg("--path")
        .arg(editor)
        .args(["--script", "res://editor/automation/worker.gd", "--"])
        .arg(input)
        .arg(output)
        .stderr(std::process::Stdio::inherit())
        .output()?;
    if !status.stdout.is_empty() {
        io::stderr().write_all(&status.stdout)?;
    }
    if !status.status.success() {
        return Err(format!("Godot worker failed: {}", status.status).into());
    }
    Ok(serde_json::from_slice(&fs::read(output)?)?)
}
