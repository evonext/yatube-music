/// Имя приложения для людей: заголовок окна, трей, диспетчер задач, Discord, список устройств
/// в аккаунте Яндекса. В коде доступно как `env!("APP_NAME")`.
const APP_NAME: &str = "YaTube Music";

fn main() {
    println!("cargo:rustc-env=APP_NAME={APP_NAME}");
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        resources::embed();
    }
}

/// Ресурсы exe: описание (его показывают диспетчер задач и свойства файла) и значок из
/// `icons/app.ico`. Без rc.exe exe собирается без ресурсов.
mod resources {
    use super::APP_NAME;
    use std::path::{Path, PathBuf};

    pub fn embed() {
        let Some(rc) = find_rc() else {
            println!("cargo:warning=rc.exe не найден, exe без значка и описания");
            return;
        };
        let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("icons").join("app.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        std::fs::copy(&icon, out.join("app.ico")).expect("icons/app.ico");
        let llvm = rc.file_name().is_some_and(|n| n.to_string_lossy().starts_with("llvm-rc"));
        let pragma = if llvm { "" } else { "#pragma code_page(65001)\n" };
        let script = format!("{pragma}1 ICON \"app.ico\"\n{}", version_info());
        std::fs::write(out.join("app.rc"), script).unwrap();

        let res = out.join("app.res");
        let ok = std::process::Command::new(rc)
            .current_dir(&out)
            // Сборка с Linux: llvm-rc кодировку берёт из аргумента, а препроцессор ему не нужен.
            .args(if llvm { &["/no-preprocess", "/c", "65001", "/fo"][..] } else { &["/nologo", "/fo"][..] })
            .arg(&res)
            .arg("app.rc")
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            println!("cargo:rustc-link-arg-bins={}", res.display());
        } else {
            println!("cargo:warning=rc.exe завершился с ошибкой, exe без значка и описания");
        }
    }

    fn version_info() -> String {
        let version = std::env::var("CARGO_PKG_VERSION").unwrap();
        let exe = std::env::var("CARGO_PKG_NAME").unwrap();
        let nums: Vec<&str> = version.split(['.', '-']).take(3).collect();
        let num = format!("{},0", nums.join(","));
        format!(
            r#"1 VERSIONINFO
FILEVERSION {num}
PRODUCTVERSION {num}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "041904B0"
    BEGIN
      VALUE "FileDescription", "{APP_NAME}"
      VALUE "ProductName", "{APP_NAME}"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "InternalName", "{exe}"
      VALUE "OriginalFilename", "{exe}.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x419, 1200
  END
END
"#
        )
    }

    fn find_rc() -> Option<PathBuf> {
        if cfg!(not(windows)) {
            return Some(PathBuf::from("/usr/bin/llvm-rc")).filter(|p| p.exists());
        }
        let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut vers: Vec<PathBuf> = std::fs::read_dir(kits).ok()?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        vers.sort();
        vers.into_iter().rev().map(|v| v.join("x64").join("rc.exe")).find(|p| p.exists())
    }
}
