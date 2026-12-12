//! Compiles the Slint interface and the Windows resources of the executable.

use std::path::PathBuf;

/// Icon sizes for the executable, as shown by Explorer and the taskbar. The
/// notification icon is drawn at run time instead, at the exact size needed.
const ICON_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 128];

/// Declares the program aware of per-monitor scaling, so that Windows hands
/// out real pixel coordinates and does not stretch the flyout.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn main() {
    slint_build::compile("ui/app.slint").expect("the Slint interface compiles");

    let icon =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("mondeck.ico");
    std::fs::write(&icon, mondeck_icon::ico(&ICON_SIZES)).expect("the icon can be written");

    let mut resources = winresource::WindowsResource::new();
    resources.set_icon(icon.to_str().expect("OUT_DIR is valid UTF-8"));
    resources.set_manifest(MANIFEST);
    resources.set("ProductName", "mondeck");
    resources.set("FileDescription", "mondeck");
    resources.compile().expect("the Windows resources compile");
}
