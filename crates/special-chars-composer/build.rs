include!("../../build_version.rs");

fn main() {
    embed_version_info(
        "SpecialCharsComposer",
        "DesktopUtils - Special Chars Composer",
        icon_art::AppIcon::SpecialCharsComposer,
    );
}
