use std::{env, fs, io, path::PathBuf, process::Command};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::var("CARGO_CFG_TARGET_OS")?.as_str() != "windows" {
        return Ok(());
    }
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=MELONDAE_REQUIRE_RESOURCES");
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-changed=windows.manifest");
    println!("cargo:rerun-if-changed=../../assets/brand/melondae.ico");

    let output = PathBuf::from(env::var("OUT_DIR")?);
    let source = output.join("melondae.rc");
    let resource = output.join("melondae.res");
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let icon = root
        .join("../../assets/brand/melondae.ico")
        .canonicalize()?;
    let manifest = root.join("windows.manifest").canonicalize()?;
    let rc_path = |path: PathBuf| -> Result<String, io::Error> {
        let path = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
        Ok(path
            .strip_prefix(r"\\?\")
            .unwrap_or(path)
            .replace('\\', "/"))
    };
    let version = env::var("CARGO_PKG_VERSION")?;
    let numeric = format!(
        "{},{},{},0",
        env::var("CARGO_PKG_VERSION_MAJOR")?,
        env::var("CARGO_PKG_VERSION_MINOR")?,
        env::var("CARGO_PKG_VERSION_PATCH")?
    );
    let script = include_str!("windows.rc")
        .replace("@ICON@", &rc_path(icon)?)
        .replace("@MANIFEST@", &rc_path(manifest)?)
        .replace("@FILEVERSION@", &numeric)
        .replace("@VERSION@", &version);
    fs::write(&source, script)?;

    let compiler = env::var_os("RC").unwrap_or_else(|| "rc.exe".into());
    let result = Command::new(compiler)
        .arg("/nologo")
        .arg("/c65001")
        .arg("/fo")
        .arg(&resource)
        .arg(&source)
        .status();
    match result {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg-bin=melondae={}", resource.display());
        }
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && env::var_os("MELONDAE_REQUIRE_RESOURCES").is_none() =>
        {
            println!(
                "cargo:warning=Windows resource compiler unavailable. Set RC to the Windows SDK rc.exe for distribution."
            );
        }
        other => {
            return Err(
                io::Error::other(format!("Windows resource compiler failed: {other:?}")).into(),
            );
        }
    }
    Ok(())
}
