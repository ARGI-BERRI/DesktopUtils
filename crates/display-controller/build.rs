include!("../../build_version.rs");

fn main() {
    embed_version_info(
        "DisplayController",
        "DesktopUtils - Display Controller",
        icon_art::AppIcon::DisplayController,
    );
}
