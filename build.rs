fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/icon.ico").set("ProductName", "Groundswell").set("FileDescription", "Groundswell");
    r.compile().expect("icon resource");
}
