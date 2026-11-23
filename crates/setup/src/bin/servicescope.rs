//! setup.exe of the ServiceScope installer folder (see lib.rs).

#![windows_subsystem = "windows"]

static APP: setup::App = setup::App {
    name: "ServiceScope",
    description: "Windows services manager",
    openrgb: false,
    lang: &[
        ("en", include_str!("../../lang/servicescope/en.json")),
        ("ru", include_str!("../../lang/servicescope/ru.json")),
        ("uk", include_str!("../../lang/servicescope/uk.json")),
        ("es", include_str!("../../lang/servicescope/es.json")),
        ("zh", include_str!("../../lang/servicescope/zh.json")),
    ],
    manifest: setup::SERVICESCOPE_MANIFEST,
    logo: include_bytes!("../../../../assets/logos/servicescope.svg"),
};

fn main() {
    std::process::exit(setup::run(&APP));
}
