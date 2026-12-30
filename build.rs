//! Puts the icons, the name and the look of the present controls of Windows into the program file.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=defaults");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=scripts/mac_defaults.py");
        let out = std::env::var("OUT_DIR").unwrap();
        assert!(
            std::process::Command::new("/usr/bin/python3")
                .args(["scripts/mac_defaults.py", &out])
                .status()
                .unwrap()
                .success()
        );
        println!("cargo:rustc-env=SAYHAND_DEFAULTS={out}/defaults");
        println!("cargo:rerun-if-changed=macos");
        println!("cargo:rerun-if-changed=scripts/native.sh");
        println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
        let exit = std::process::Command::new("/bin/bash")
            .arg("scripts/native.sh")
            .arg(std::env::var_os("OUT_DIR").unwrap())
            .status()
            .expect("Swift compiler");
        assert!(exit.success(), "Swift build failed");
    }
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!(
            "cargo:rustc-env=SAYHAND_DEFAULTS={}/defaults",
            std::env::var("CARGO_MANIFEST_DIR").unwrap()
        );
    }
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    winresource::WindowsResource::new()
        .set("ProductName", "SayHand")
        .set("FileDescription", "SayHand")
        // the numbers are in src/tray.rs
        .set_icon_with_id("assets/icon.ico", "1")
        .set_icon_with_id("assets/icon-off.ico", "2")
        .set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
</assembly>"#,
        )
        .compile()
        .expect("the resources of the program");
}
