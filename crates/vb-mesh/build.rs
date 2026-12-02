//! Check the 3D shaders (src/gpu.wgsl) when the crate builds: each
//! section with the shared part, parsed and validated as wgpu will, so a
//! mistake in a shader is a build error rather than a failure on screen.

fn main() {
    println!("cargo:rerun-if-changed=src/gpu.wgsl");
    let all = std::fs::read_to_string("src/gpu.wgsl").expect("src/gpu.wgsl");
    let common_at = all.find("// @common\n").expect("@common");
    let header = &all[..common_at];
    let part = |name: &str| -> &str {
        let start = all
            .find(&format!("// @{name}\n"))
            .unwrap_or_else(|| panic!("@{name}"));
        let rest = &all[start..];
        let end = rest[1..].find("\n// @").map_or(rest.len(), |e| e + 2);
        &rest[..end]
    };
    for section in ["mesh", "comp", "ray"] {
        let src = format!("{header}{}\n{}", part("common"), part(section));
        let module = match naga::front::wgsl::parse_str(&src) {
            Ok(m) => m,
            Err(e) => panic!("gpu.wgsl @{section}:\n{}", e.emit_to_string(&src)),
        };
        let mut v = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        if let Err(e) = v.validate(&module) {
            panic!("gpu.wgsl @{section}:\n{}", e.emit_to_string(&src));
        }
    }
}
