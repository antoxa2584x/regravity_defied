//! The build pipeline shared by the command line and the GUI: extract the
//! embedded game sources plus the track pack into a temporary work tree, build
//! each platform in Docker, and copy the finished ROMs to the output folder.
//! Progress is reported through `Event`s.

use crate::docker::{self, Docker};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// The in-game mod label is "<NAME> MOD" in a 24-byte buffer (main.c).
pub const MAX_NAME_LEN: usize = 16;

pub struct Target {
    pub key: &'static str,
    pub label: &'static str,
    pub short: &'static str,
    image: &'static str,
    release_dir: &'static str,
    extension: &'static str,
}

pub const TARGETS: &[Target] = &[
    Target { key: "gba", label: "Game Boy Advance", short: "GBA", image: docker::ARM_IMAGE, release_dir: "release/gba", extension: "gba" },
    Target { key: "nds", label: "Nintendo DS / DSi", short: "DS", image: docker::ARM_IMAGE, release_dir: "release/nds", extension: "nds" },
    Target { key: "3ds", label: "Nintendo 3DS / 2DS", short: "3DS", image: docker::ARM_IMAGE, release_dir: "release/3ds", extension: "3dsx" },
    Target { key: "psp", label: "Sony PSP", short: "PSP", image: docker::PSP_IMAGE, release_dir: "release/psp", extension: "zip" },
];

pub enum Event {
    /// A status message worth showing everywhere (CLI included).
    Info(String),
    /// Raw tool output (compiler lines, image download progress).
    Log(String),
    TargetStarted(usize),
    /// Output files, or an error with the tail of the build log.
    TargetFinished(usize, Result<Vec<PathBuf>, String>),
}

pub struct Request {
    pub mrg: Vec<u8>,
    pub name: String,
    /// Indices into TARGETS.
    pub targets: Vec<usize>,
    pub out_dir: PathBuf,
    pub batteryless: bool,
    pub keep_work: bool,
}

/// The mod name, restricted to what is safe in Makefile targets, file names and
/// the in-game label. `explicit` names are rejected rather than shortened.
pub fn mod_name(raw: &str, explicit: bool) -> Result<String, String> {
    let name: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let name = name.trim_matches('_').to_string();
    if name.is_empty() {
        return Err(if explicit {
            "Use letters, digits, - or _".into()
        } else {
            format!("'{raw}' can't be used as a mod name")
        });
    }
    if name.len() > MAX_NAME_LEN {
        if explicit {
            return Err(format!("At most {MAX_NAME_LEN} characters"));
        }
        return Ok(name[..MAX_NAME_LEN].trim_end_matches('_').to_string());
    }
    Ok(name)
}

/// The default name: the .mrg file name, sanitized.
pub fn default_name(mrg: &Path) -> String {
    let stem = mrg.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    mod_name(&stem, false).unwrap_or_else(|_| "custom".into())
}

/// Windows canonicalize() returns \\?\C:\... paths; show (and use) the plain form.
pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if !s.starts_with("UNC\\") => PathBuf::from(s),
        _ => p,
    }
}

/// A "ReGravity_Defied_<name>_v<ver>" folder next to the .mrg.
pub fn default_out_dir(mrg: &Path, name: &str) -> PathBuf {
    mrg.canonicalize()
        .ok()
        .map(strip_verbatim)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join(format!("ReGravity_Defied_{name}_v{GAME_VERSION}"))
}

/// Extract the embedded build tree into `work`. All files get the same, slightly
/// older timestamp and the pre-generated icons a newer one, so `make` never
/// tries to regenerate an icon (that needs Pillow, which the images lack).
fn extract(work: &Path) -> Result<(), String> {
    let base = SystemTime::now() - Duration::from_secs(120);
    for (rel, data) in FILES {
        let path = work.join(rel);
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::write(&path, data).map_err(|e| format!("writing {}: {e}", path.display()))?;
        let stamp = if rel.starts_with("assets/") && (rel.ends_with(".bmp") || rel.ends_with(".png")) {
            base + Duration::from_secs(60)
        } else {
            base
        };
        if let Ok(f) = fs::File::options().write(true).open(&path) {
            let _ = f.set_modified(stamp);
        }
    }
    Ok(())
}

fn build_script(t: &Target, batteryless: bool) -> String {
    let jobs = "-j$(nproc)";
    match t.key {
        // devkitARM isn't on the image's PATH; the GBA Makefile takes the prefix.
        "gba" => {
            let cross = "CROSS=/opt/devkitpro/devkitARM/bin/arm-none-eabi-";
            let mut s = format!("make {jobs} {cross}");
            if batteryless {
                s += &format!(" && make {jobs} {cross} BATTERYLESS=1");
            }
            s
        }
        "nds" => format!("make {jobs} -f Makefile.nds"),
        "3ds" => format!("make {jobs} -f Makefile.3ds"),
        _ => format!("make {jobs} -f Makefile.psp"),
    }
}

/// Build every requested target. Returns all files written; per-target failures
/// are reported through `TargetFinished` and summarized in the error.
pub fn build(req: &Request, dock: Docker, emit: &mut dyn FnMut(Event)) -> Result<Vec<PathBuf>, String> {
    let work = std::env::temp_dir().join(format!(
        "regravity-builder-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
    ));
    let result = (|| {
        extract(&work)?;
        fs::create_dir_all(work.join("levels")).map_err(|e| e.to_string())?;
        fs::write(work.join("levels").join(format!("{}.mrg", req.name)), &req.mrg).map_err(|e| e.to_string())?;
        build_targets(req, dock, &work, emit)
    })();
    if req.keep_work {
        emit(Event::Info(format!("Build tree kept at {}", work.display())));
    } else {
        let _ = fs::remove_dir_all(&work);
    }
    result
}

fn build_targets(req: &Request, dock: Docker, work: &Path, emit: &mut dyn FnMut(Event)) -> Result<Vec<PathBuf>, String> {
    let mut built = Vec::new();
    let mut failed = Vec::new();
    for &i in &req.targets {
        let t = &TARGETS[i];
        emit(Event::TargetStarted(i));
        let start = Instant::now();
        let mut log = Vec::<String>::new();
        let outcome = (|| -> Result<Vec<PathBuf>, String> {
            dock.ensure_image(t.image, &mut |l| emit(Event::Log(l)))?;
            let ok = dock.run(t.image, work, &build_script(t, req.batteryless && t.key == "gba"), &mut |l| {
                emit(Event::Log(l.clone()));
                log.push(l);
            })?;
            if !ok {
                let tail = log[log.len().saturating_sub(30)..].join("\n");
                return Err(format!("build failed. Last lines of the build log:\n{tail}"));
            }
            fs::create_dir_all(&req.out_dir).map_err(|e| format!("can't create {}: {e}", req.out_dir.display()))?;
            let mut files: Vec<_> = fs::read_dir(work.join(t.release_dir))
                .map_err(|e| e.to_string())?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == t.extension))
                .collect();
            files.sort();
            let mut out = Vec::new();
            for f in &files {
                let dst = req.out_dir.join(f.file_name().unwrap());
                fs::copy(f, &dst).map_err(|e| format!("copying {}: {e}", dst.display()))?;
                out.push(dst);
            }
            Ok(out)
        })();
        match &outcome {
            Ok(files) => {
                built.extend(files.iter().cloned());
                emit(Event::Info(format!("{} done in {:.0} s", t.label, start.elapsed().as_secs_f64())));
            }
            Err(_) => failed.push(t.label),
        }
        emit(Event::TargetFinished(i, outcome));
    }
    if failed.is_empty() { Ok(built) } else { Err(format!("failed: {}", failed.join(", "))) }
}
