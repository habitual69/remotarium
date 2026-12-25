//! Gives the Windows program its icon and the name that Task Manager shows.
fn main() {
    println!("cargo::rerun-if-changed=../../packaging/icon.ico");
    println!("cargo::rerun-if-env-changed=REMOTARIUM_REPOSITORY");
    #[cfg(windows)]
    {
        let mut about = winresource::WindowsResource::new();
        about.set_icon("../../packaging/icon.ico");
        about.set("FileDescription", "Remotarium");
        about.set("ProductName", "Remotarium");
        // The program works without them.
        if let Err(e) = about.compile() {
            println!("cargo::warning=no icon: {e}");
        }
    }
}
