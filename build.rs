//! Puts the icon and the version into the Windows program.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    // without them the program works just as well, so this is no reason to stop
    if let Err(e) = add_resources() {
        println!("cargo:warning=The program gets no icon: {e}");
    }
}

fn add_resources() -> Result<(), String> {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let version = env!("CARGO_PKG_VERSION");
    let text = std::fs::read_to_string("assets/app.rc").map_err(|e| format!("assets/app.rc: {e}"))?;
    let rc = out.join("app.rc");
    let text = text.replace("@NUMBERS@", &format!("{},0", version.replace('.', ","))).replace("@VERSION@", version);
    std::fs::write(&rc, text).map_err(|e| format!("{}: {e}", rc.display()))?;

    let gnu = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "gnu");
    let result = out.join(if gnu { "app.o" } else { "app.res" });
    let mut command = if gnu {
        let mut c = Command::new("x86_64-w64-mingw32-windres");
        c.arg("--include-dir=.").arg(&rc).arg("-O").arg("coff").arg("-o").arg(&result);
        c
    } else {
        let mut c = Command::new(find_rc());
        c.args(["/nologo", "/i", ".", "/fo"]).arg(&result).arg(&rc);
        c
    };
    // the icon is found from here
    let status = command.current_dir("assets").status().map_err(|e| format!("the resource compiler doesn't start ({e})"))?;
    if !status.success() {
        return Err(format!("the resource compiler ended with {status}"));
    }
    println!("cargo:rustc-link-arg-bins={}", result.display());
    Ok(())
}

/// rc.exe is part of the Windows SDK. It is only in the search path when vcvars64.bat has run, so look for it.
fn find_rc() -> PathBuf {
    let in_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("rc.exe").is_file()));
    if in_path {
        return "rc.exe".into();
    }
    let kits = std::env::var_os("ProgramFiles(x86)").map(|p| Path::new(&p).join("Windows Kits/10/bin"));
    let mut found: Vec<PathBuf> = kits
        .and_then(|k| std::fs::read_dir(k).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop().unwrap_or_else(|| "rc.exe".into())
}
