//! Resolve helpers installed just for Lilt without modifying the user's PATH.
use anyhow::{Context, Result};
use directories::BaseDirs;
use std::{env, process::Command};

pub fn tool(name: &str) -> Command {
    let Some(dirs) = BaseDirs::new() else {
        return Command::new(name);
    };
    let tools = dirs.data_local_dir().join("lilt/tools");
    if !tools.is_dir() {
        return Command::new(name);
    }
    let private = tools.join(format!("{name}{}", env::consts::EXE_SUFFIX));
    let mut cmd = if private.is_file() {
        Command::new(private)
    } else {
        Command::new(name)
    };
    // yt-dlp starts FFmpeg, ffprobe and its JavaScript runtime itself.
    let path = env::var_os("PATH").unwrap_or_default();
    if let Ok(path) = env::join_paths(std::iter::once(tools).chain(env::split_paths(&path))) {
        cmd.env("PATH", path);
    }
    cmd
}

fn version(name: &str, arg: &str) -> Option<String> {
    let output = tool(name).arg(arg).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()?
            .to_owned(),
    )
}

pub fn doctor() -> Result<()> {
    println!(
        "Lilt {}  {} / {}",
        env!("CARGO_PKG_VERSION"),
        env::consts::OS,
        env::consts::ARCH
    );
    // Open the real control channel. No track is loaded and no library is opened.
    let playback = crate::player::Player::new(0).map(drop);
    match &playback {
        Ok(()) => println!("  mpv       playback connection OK"),
        Err(e) => println!("  mpv       {e:#}"),
    }
    for (name, arg) in [
        ("ffmpeg", "-version"),
        ("ffprobe", "-version"),
        ("yt-dlp", "--version"),
    ] {
        let info = version(name, arg).unwrap_or_else(|| "missing or could not start".into());
        println!("  {name:<9} {info}");
    }
    let js = version("deno", "--version")
        .or_else(|| version("node", "--version").map(|v| format!("node {v}")))
        .unwrap_or_else(|| "missing".into());
    println!("  JS        {js}   (YouTube needs Deno 2.3+ or Node 22+)");
    println!("  Library   {}", crate::library::db_path()?.display());
    playback.context("Install mpv or rerun the Lilt installer")
}
