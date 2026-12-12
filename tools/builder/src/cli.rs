//! Command-line interface: `regravity-builder [OPTIONS] <pack.mrg>`.

use crate::docker::Docker;
use crate::engine::{self, Event, Request, GAME_VERSION, MAX_NAME_LEN, TARGETS};
use crate::mrg;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

struct Options {
    mrg: Option<PathBuf>,
    targets: Vec<usize>,
    name: Option<String>,
    out: Option<PathBuf>,
    batteryless: bool,
    check_only: bool,
    keep_work: bool,
}

fn usage() {
    println!(
        "regravity-builder {ver} - build ReGravity Defied v{game} with your own track pack

USAGE:
    regravity-builder                       open the builder window
    regravity-builder [OPTIONS] <pack.mrg>  build from the command line
    regravity-builder --gui [pack.mrg]      open the window (from a terminal)
    (or drag a .mrg file onto regravity-builder.exe to open it in the window)

OPTIONS:
    -t, --targets LIST   Platforms to build, comma-separated: gba,nds,3ds,psp (default: all)
    -n, --name NAME      Mod name shown in game and used in file names (default: the
                         .mrg file name). Letters, digits, - and _; up to {max} chars.
    -o, --out DIR        Where to put the ROMs (default: a folder next to the .mrg)
        --batteryless    Also build GBA ROMs for battery-less reproduction carts
        --check          Only validate the track pack, don't build
        --keep-work      Keep the temporary build tree (for debugging)
    -h, --help           Show this help

REQUIREMENTS:
    Docker (Docker Desktop, or Docker inside WSL on Windows). The first build
    downloads the devkitPro and pspdev toolchain images (a few GB).",
        ver = env!("CARGO_PKG_VERSION"),
        game = GAME_VERSION,
        max = MAX_NAME_LEN
    );
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        mrg: None,
        targets: (0..TARGETS.len()).collect(),
        name: None,
        out: None,
        batteryless: false,
        check_only: false,
        keep_work: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| it.next().cloned().ok_or(format!("{flag} needs a value"));
        match a.as_str() {
            "-h" | "--help" | "/?" => return Err(String::new()),
            "-t" | "--targets" => {
                let list = value(a)?;
                o.targets.clear();
                for t in list.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) {
                    let t = if t == "ds" { "nds".to_string() } else { t };
                    let i = TARGETS.iter().position(|k| k.key == t).ok_or(format!("unknown target '{t}' (use gba, nds, 3ds, psp)"))?;
                    if !o.targets.contains(&i) {
                        o.targets.push(i);
                    }
                }
                if o.targets.is_empty() {
                    return Err("--targets is empty".into());
                }
                o.targets.sort();
            }
            "-n" | "--name" => o.name = Some(value(a)?),
            "-o" | "--out" => o.out = Some(PathBuf::from(value(a)?)),
            "--batteryless" => o.batteryless = true,
            "--check" => o.check_only = true,
            "--keep-work" => o.keep_work = true,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            _ if o.mrg.is_some() => return Err("only one .mrg file can be built at a time".into()),
            _ => o.mrg = Some(PathBuf::from(a)),
        }
    }
    Ok(o)
}

pub fn main(args: &[String]) -> ExitCode {
    let o = match parse_args(args) {
        Err(msg) => {
            if !msg.is_empty() {
                println!("error: {msg}\n");
            }
            usage();
            return if msg.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(2) };
        }
        Ok(o) => o,
    };
    let Some(mrg_path) = o.mrg.clone() else {
        usage();
        return ExitCode::from(2);
    };
    match run(o, mrg_path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("\nerror: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(o: Options, mrg_path: PathBuf) -> Result<(), String> {
    let data = fs::read(&mrg_path).map_err(|e| format!("can't read {}: {e}", mrg_path.display()))?;
    let name = match &o.name {
        Some(n) => engine::mod_name(n, true).map_err(|e| format!("mod name '{n}': {e}"))?,
        None => engine::default_name(&mrg_path),
    };

    println!("Track pack: {} ({} bytes), mod name \"{name}\"", mrg_path.display(), data.len());
    let report = mrg::validate(&data);
    if let Some(pack) = &report.pack {
        for (league, tracks) in mrg::LEAGUE_NAMES.iter().zip(&pack.leagues) {
            let longest = tracks.iter().max_by_key(|t| t.points);
            println!(
                "  {league}: {} tracks{}",
                tracks.len(),
                longest.map(|t| format!(" (longest: \"{}\", {} points)", t.name, t.points)).unwrap_or_default()
            );
        }
    }
    for w in &report.warnings {
        println!("  warning: {w}");
    }
    if !report.errors.is_empty() {
        for e in &report.errors {
            println!("  error: {e}");
        }
        return Err("the track pack is invalid; nothing was built".into());
    }
    println!("  Track pack OK.");
    if o.check_only {
        return Ok(());
    }

    let dock = Docker::detect()?;
    println!("Using {}.", dock.describe());

    let req = Request {
        mrg: data,
        out_dir: o.out.clone().unwrap_or_else(|| engine::default_out_dir(&mrg_path, &name)),
        name,
        targets: o.targets.clone(),
        batteryless: o.batteryless,
        keep_work: o.keep_work,
    };
    let mut downloading = false;
    let result = engine::build(&req, dock, &mut |ev| match ev {
        Event::Info(s) => println!("  {s}"),
        // Show image downloads (they can take minutes); hide compiler chatter.
        Event::Log(s) => {
            if s.starts_with("Downloading ") || s.starts_with("Preparing ") {
                downloading = true;
            }
            if downloading && (s.contains("Pull complete") || s.starts_with("Status:") || s.starts_with("Downloading ") || s.starts_with("Preparing ")) {
                println!("  {s}");
            }
        }
        Event::TargetStarted(i) => {
            downloading = false;
            println!("Building {}...", TARGETS[i].label);
        }
        Event::TargetFinished(_, Ok(files)) => {
            for f in files {
                println!("  {}", f.display());
            }
        }
        Event::TargetFinished(_, Err(e)) => println!("  {e}"),
    });
    let files = result?;
    println!("\n{} file(s) in {}", files.len(), req.out_dir.display());
    Ok(())
}
