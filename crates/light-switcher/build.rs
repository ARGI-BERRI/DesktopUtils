include!("../../build_version.rs");

fn main() {
    embed_version_info(
        "LightSwitcher",
        "DesktopUtils - Light Switcher",
        icon_art::AppIcon::LightSwitcher,
    );
}
