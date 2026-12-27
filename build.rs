fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=src/sea.hlsl");
    println!("cargo:rerun-if-changed=build.rs");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/icon.ico").set("ProductName", "Groundswell").set("FileDescription", "Groundswell");
    r.compile().expect("icon resource");
    for (name, kind) in [("points_vs", "vs_4_1"), ("points_ps", "ps_4_1"), ("colour_vs", "vs_4_1"), ("colour_ps", "ps_4_1")] {
        shader(name, kind);
    }
}

/// Turns one function of sea.hlsl into what the graphics card reads.
fn shader(name: &str, kind: &str) {
    use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
    use windows::core::{PCSTR, s};
    let code = std::fs::read("src/sea.hlsl").unwrap();
    let (name0, kind0) = (format!("{name}\0"), format!("{kind}\0"));
    let (mut out, mut errors) = (None, None);
    let done = unsafe { D3DCompile(code.as_ptr() as *const _, code.len(), s!("sea.hlsl"), None, None, PCSTR(name0.as_ptr()), PCSTR(kind0.as_ptr()), D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut out, Some(&mut errors)) };
    let bytes = |b: &windows::Win32::Graphics::Direct3D::ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec() };
    if done.is_err() {
        panic!("{name}: {}", errors.map(|e| String::from_utf8_lossy(&bytes(&e)).into_owned()).unwrap_or_default());
    }
    let to = std::path::Path::new(&std::env::var_os("OUT_DIR").unwrap()).join(format!("{name}.cso"));
    std::fs::write(to, bytes(&out.unwrap())).unwrap();
}
