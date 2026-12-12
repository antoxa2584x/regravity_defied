//! Running the build containers. Uses `docker` on PATH (Docker Desktop, Linux),
//! or — on Windows machines where Docker only lives inside WSL — `wsl -e docker`,
//! translating bind-mount paths to their /mnt/<drive>/ form.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// devkitPro's official image: devkitARM + libgba/libnds/calico/libctru, python3, zip.
pub const ARM_IMAGE: &str = "devkitpro/devkitarm:latest";
/// pspdev's official image, plus `zip` for the EBOOT folder archive. Built locally
/// once (tagged below) and reused by later runs.
pub const PSP_BASE_IMAGE: &str = "pspdev/pspdev:latest";
pub const PSP_IMAGE: &str = "regravity-builder-psp:1";
const PSP_DOCKERFILE: &str = "FROM pspdev/pspdev:latest\nRUN apk add --no-cache make zip\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Docker {
    Native,
    Wsl,
}

/// A child process that never opens a console window of its own (the GUI build
/// has no console, and every `docker`/`wsl` call would otherwise flash one).
fn quiet(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

impl Docker {
    /// Find a working Docker daemon, or explain how to get one.
    pub fn detect() -> Result<Docker, String> {
        let probe = |mut c: Command| {
            c.args(["version", "--format", "{{.Server.Version}}"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        if probe(quiet("docker")) {
            return Ok(Docker::Native);
        }
        if cfg!(windows) {
            let mut c = quiet("wsl");
            c.args(["-e", "docker"]);
            if probe(c) {
                return Ok(Docker::Wsl);
            }
        }
        Err("Docker isn't available. Install Docker Desktop (or Docker inside WSL) and make \
             sure the daemon is running, then try again."
            .into())
    }

    pub fn describe(self) -> &'static str {
        match self {
            Docker::Native => "docker",
            Docker::Wsl => "docker (via WSL)",
        }
    }

    pub fn command(self) -> Command {
        match self {
            Docker::Native => quiet("docker"),
            Docker::Wsl => {
                let mut c = quiet("wsl");
                c.args(["-e", "docker"]);
                c
            }
        }
    }

    /// A host directory as the docker daemon sees it, for `-v host:container`.
    pub fn mount_path(self, p: &Path) -> String {
        let s = p.to_string_lossy().replace("\\\\?\\", "");
        match self {
            Docker::Native => s,
            Docker::Wsl => {
                let s = s.replace('\\', "/");
                let b = s.as_bytes();
                if b.len() >= 2 && b[1] == b':' {
                    format!("/mnt/{}{}", (b[0] as char).to_ascii_lowercase(), &s[2..])
                } else {
                    s
                }
            }
        }
    }

    fn image_exists(self, image: &str) -> bool {
        self.command()
            .args(["image", "inspect", image])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// Make sure `image` is available locally, pulling it (or for the PSP image,
    /// building it) on first use. Progress lines go to `on_line`.
    pub fn ensure_image(self, image: &str, on_line: &mut dyn FnMut(String)) -> Result<(), String> {
        if self.image_exists(image) {
            return Ok(());
        }
        let (ok, err) = if image == PSP_IMAGE {
            on_line(format!("Preparing the PSP build image from {PSP_BASE_IMAGE} (first run only)..."));
            let mut c = self.command();
            c.args(["build", "-t", PSP_IMAGE, "-"]);
            run_streaming(c, Some(PSP_DOCKERFILE), on_line)?
        } else {
            on_line(format!("Downloading {image} (first run only, this can take a while)..."));
            let mut c = self.command();
            c.args(["pull", image]);
            run_streaming(c, None, on_line)?
        };
        if ok { Ok(()) } else { Err(format!("couldn't get {image}: {}", err.trim())) }
    }

    /// `docker run --rm` the shell command `script` in `image`, with `work`
    /// mounted at /work, streaming the combined output to `on_line`.
    pub fn run(self, image: &str, work: &Path, script: &str, on_line: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut c = self.command();
        c.args(["run", "--rm", "-v"])
            .arg(format!("{}:/work", self.mount_path(work)))
            .args(["-w", "/work", image, "sh", "-c"])
            .arg(format!("({script}) 2>&1"));
        let (ok, err) = run_streaming(c, None, on_line)?;
        for l in err.lines() {
            on_line(l.to_string());
        }
        Ok(ok)
    }
}

/// Run `cmd`, feeding `stdin` if given, calling `on_line` for each stdout line as
/// it arrives. Returns success and the collected stderr.
fn run_streaming(mut cmd: Command, stdin: Option<&str>, on_line: &mut dyn FnMut(String)) -> Result<(bool, String), String> {
    let mut child = cmd
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run docker: {e}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        match line {
            Ok(l) => on_line(l),
            Err(_) => break,
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok((status.success(), err_thread.join().unwrap_or_default()))
}
