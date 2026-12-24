//! The Android/TV app reuses the engine crates, so they must stay free of egui.
use std::process::Command;

#[test]
fn engine_crates_do_not_depend_on_egui() {
    for krate in ["rt-rc", "rt-core", "rt-forms"] {
        let out = Command::new(env!("CARGO"))
            .args(["tree", "-p", krate, "-e", "normal", "--prefix", "none"])
            .output()
            .expect("cargo tree runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let tree = String::from_utf8_lossy(&out.stdout);
        assert!(tree.starts_with(krate));
        assert!(
            !tree.contains("egui") && !tree.contains("eframe"),
            "{krate} pulls in egui:\n{tree}"
        );
    }
}
