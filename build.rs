#[path = "src/subs/tiny_release.rs"]
mod tiny_release;

// Native distribution can carry the unmodified standalone CLI as a compressed
// installer resource. A source build can also use the verified sibling file.
fn speech_installer(out: &std::path::Path) {
    use sha2::{Digest, Sha256};
    println!("cargo:rerun-if-env-changed=FC_TINYASR_CLI");
    println!("cargo:rerun-if-changed=src/subs/tiny_release.rs");
    let payload = if let Some(file) = std::env::var_os("FC_TINYASR_CLI") {
        let path = std::path::PathBuf::from(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let data = std::fs::read(path).expect("FC_TINYASR_CLI is not readable");
        assert_eq!(data.len() as u64, tiny_release::BYTES, "wrong TinyASR executable size");
        assert_eq!(format!("{:x}", Sha256::digest(&data)), tiny_release::SHA256, "wrong TinyASR SHA-256");
        zstd::bulk::compress(&data, 6).expect("TinyASR installer compression")
    } else {
        Vec::new()
    };
    std::fs::write(out.join("tinyasr-cli.exe.zst"), payload).unwrap();
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(fc_publish_dev)");
    println!("cargo:rustc-check-cfg=cfg(fc_creator)");
    for key in ["FC_SHARE_LOCAL_TEST","FC_GOOGLE_CLIENT_ID","FC_SHARE_EXCHANGE","FC_CREATOR"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let private = std::env::var("FC_SHARE_LOCAL_TEST").as_deref() == Ok("1");
    if private {
        println!("cargo:rustc-cfg=fc_publish_dev");
    }
    // A build that can post to YouTube must use the official API only.
    if private || std::env::var("FC_CREATOR").as_deref() == Ok("1") ||
       (std::env::var_os("FC_GOOGLE_CLIENT_ID").is_some() && std::env::var_os("FC_SHARE_EXCHANGE").is_some()) {
        println!("cargo:rustc-cfg=fc_creator");
    }
    // Make small, immediately available swatches once, at build time.
    // The full-size wallpaper is decoded only when actually selected.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    speech_installer(&out);
    for name in [
        "silk", "onyx", "tide", "platinum", "graphite", "wave", "sunset",
    ] {
        let path = format!("assets/glass/{name}.webp");
        println!("cargo:rerun-if-changed={path}");
        let photo = image::open(&path)
            .unwrap_or_else(|e| panic!("{path}: {e}"))
            .into_rgb8();
        assert_eq!(photo.width() * 4, photo.height() * 5, "{path} must be 5:4");
        // Filter each level from the original RGB photo. Add opaque alpha here
        // so opening the picker only copies the seven ready-to-upload buffers.
        let rgba_mip = |w, h| {
            let mip = image::imageops::thumbnail(&photo, w, h);
            image::DynamicImage::ImageRgb8(mip).into_rgba8()
        };
        let small = rgba_mip(320, 256);
        std::fs::write(out.join(format!("{name}.rgba")), small.as_raw()).unwrap();

        // A prefiltered intermediate mip for the first frame after a click.
        // Premultiplied RGBA can go directly into the texture upload buffer.
        let rgba = rgba_mip(1280, 1024);
        let data = zstd::bulk::compress(rgba.as_raw(), 4).expect("wallpaper mip");
        std::fs::write(out.join(format!("{name}.rgba.zst")), data).unwrap();

        // Full-image sRGB luma percentiles for adapting the glass tint.
        let mut bins = [0_u64; 256];
        for rgb in photo.as_raw().chunks_exact(3) {
            let y = 2126 * u32::from(rgb[0]) + 7152 * u32::from(rgb[1]) + 722 * u32::from(rgb[2]);
            bins[((y + 5000) / 10000) as usize] += 1;
        }
        for i in 1..bins.len() {
            bins[i] += bins[i - 1];
        }
        let tone = |p: u64| bins.partition_point(|&n| n * 100 < bins[255] * p) as u8;
        std::fs::write(out.join(format!("{name}.tones")), [tone(5), tone(95)]).unwrap();
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // Cargo represents the optional fourth numeric release component as build metadata.
    let version = env!("CARGO_PKG_VERSION").replace('+', ".");
    println!("cargo:rustc-env=FASTCLIPPER_VERSION={version}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico");
        let parts = version.split('.').chain(std::iter::repeat("0")).take(4)
            .fold(0u64, |n, s| (n << 16) | u64::from(s.parse::<u16>().unwrap()));
        r.set("ProductVersion", &version).set("FileVersion", &version);
        r.set_version_info(winresource::VersionInfo::FILEVERSION, parts);
        r.set_version_info(winresource::VersionInfo::PRODUCTVERSION, parts);
        // полные сведения о файле и манифест: по ним система и антивирусы понимают, что это обычная программа
        r.set("ProductName", "FastClipper");
        r.set("FileDescription", "FastClipper");
        r.set("CompanyName", "FastClipper");
        r.set("LegalCopyright", "(c) 2026 Elias (E1LlAS), modafinil7");
        r.set("OriginalFilename", "FastClipper.exe");
        r.set("InternalName", "FastClipper");
        let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="FastClipper.FastClipper" version="__ASSEMBLY_VERSION__" processorArchitecture="*"/>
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
</assembly>"#;
        let asm_version = format!("{}.{}.{}.{}", parts >> 48, (parts >> 32) & 65535, (parts >> 16) & 65535, parts & 65535);
        r.set_manifest(&manifest.replace("__ASSEMBLY_VERSION__", &asm_version));
        r.compile().expect("failed to embed FastClipper Windows resources");
    }
}
