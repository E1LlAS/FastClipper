fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let version = concat!(env!("CARGO_PKG_VERSION"), ".1");
    println!("cargo:rustc-env=FASTCLIPPER_VERSION={version}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico");
        let parts = version.split('.').chain(std::iter::repeat("0")).take(4)
            .fold(0u64, |n, s| (n << 16) | u64::from(s.parse::<u16>().unwrap()));
        r.set("ProductVersion", version).set("FileVersion", version);
        r.set_version_info(winresource::VersionInfo::FILEVERSION, parts);
        r.set_version_info(winresource::VersionInfo::PRODUCTVERSION, parts);
        // полные сведения о файле и манифест: по ним система и антивирусы понимают, что это обычная программа
        r.set("ProductName", "FastClipper");
        r.set("FileDescription", "FastClipper");
        r.set("CompanyName", "FastClipper");
        r.set("LegalCopyright", "(c) 2026 Elias (E1LlAS), modafinil7");
        r.set("OriginalFilename", "FastClipper.exe");
        r.set("InternalName", "FastClipper");
        r.set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="FastClipper.FastClipper" version="1.0.0.0" processorArchitecture="*"/>
  <description>FastClipper</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    </windowsSettings>
  </application>
</assembly>"#,
        );
        r.compile().expect("failed to embed FastClipper Windows resources");
    }
}
