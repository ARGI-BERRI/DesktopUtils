include!("../../build_version.rs");

fn main() {
    embed_version_info(
        "NoRoundedCorners",
        "DesktopUtils - No Rounded Corners",
        icon_art::AppIcon::NoRoundedCorners,
    );
}
