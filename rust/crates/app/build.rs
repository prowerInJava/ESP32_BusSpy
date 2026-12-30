use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let icon = root.join("data/app.ico");
    let version_file = root.join("HOST_VERSION");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", version_file.display());
    println!("cargo:rerun-if-changed={}", Path::new(file!()).display());

    let version = fs::read_to_string(&version_file)
        .expect("read HOST_VERSION")
        .trim()
        .to_string();
    let mut parts = version.split('.').map(|part| {
        part.parse::<u16>()
            .unwrap_or_else(|_| panic!("invalid HOST_VERSION component: {part}"))
    });
    let major = parts.next().expect("major version");
    let minor = parts.next().expect("minor version");
    let patch = parts.next().expect("patch version");
    let build = parts.next().expect("build version");
    assert!(
        parts.next().is_none(),
        "HOST_VERSION must have four components"
    );

    let rc_file = out_dir.join("busspy.rc");
    let res_file = out_dir.join("busspy.res");
    let icon_path = icon
        .canonicalize()
        .unwrap_or_else(|error| panic!("resolve {}: {error}", icon.display()))
        .to_string_lossy()
        .replace('\\', "\\\\");
    let rc = format!(
        r#"1 ICON "{icon_path}"
1 VERSIONINFO
 FILEVERSION {major},{minor},{patch},{build}
 PRODUCTVERSION {major},{minor},{patch},{build}
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0x0L
 FILETYPE 1
 BEGIN
  BLOCK "StringFileInfo"
  BEGIN
   BLOCK "040904b0"
   BEGIN
    VALUE "CompanyName", "BusSpy\0"
    VALUE "FileDescription", "BusSpyTool\0"
    VALUE "FileVersion", "{version}\0"
    VALUE "InternalName", "busspy-app\0"
    VALUE "OriginalFilename", "busspy-app.exe\0"
    VALUE "ProductName", "BusSpyTool\0"
    VALUE "ProductVersion", "{version}\0"
   END
  END
  BLOCK "VarFileInfo"
  BEGIN
   VALUE "Translation", 0x409, 1200
  END
 END
"#
    );
    fs::write(&rc_file, rc).expect("write generated resource script");
    let rc_exe = find_rc_exe().unwrap_or_else(|| {
        panic!(
            "rc.exe not found; install the Windows SDK or set RC_EXE to the resource compiler path"
        )
    });
    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .unwrap_or_else(|error| panic!("run {}: {error}", rc_exe.display()));
    assert!(status.success(), "rc.exe failed with {status}");
    println!("cargo:rustc-link-arg-bin=busspy-app={}", res_file.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Some(path) = env::var_os("RC_EXE") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x64",
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => return None,
    };
    let sdk = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("ProgramFiles(x86)")
                .or_else(|| env::var_os("ProgramFiles"))
                .map(|root| PathBuf::from(root).join("Windows Kits").join("10"))
        })?;
    let bin = sdk.join("bin");
    let mut candidates: Vec<PathBuf> = fs::read_dir(bin)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(arch).join("rc.exe"))
        .filter(|path| path.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}
