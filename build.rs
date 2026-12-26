//! 내장 글꼴을 deflate 로 압축해 실행 파일에 넣는다(약 1.4MB 에서 0.8MB 로 준다).

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    let fonts = [
        ("ubuntu", epaint_default_fonts::UBUNTU_LIGHT),
        ("hack", epaint_default_fonts::HACK_REGULAR),
        ("noto_emoji", epaint_default_fonts::NOTO_EMOJI_REGULAR),
        ("emoji_icon", epaint_default_fonts::EMOJI_ICON),
    ];
    let mut code = String::from(
        "/// 압축한 글꼴과 푼 크기. 순서는 Ubuntu, Hack, Noto Emoji, 아이콘.\n\
         static PACKED_FONTS: [(&[u8], usize); 4] = [\n",
    );
    for (name, data) in fonts {
        let packed = miniz_oxide::deflate::compress_to_vec(data, 10);
        let path = Path::new(&out).join(name);
        std::fs::write(&path, packed).expect("글꼴 쓰기");
        code += &format!("    (include_bytes!({path:?}), {}),\n", data.len());
    }
    code += "];\n";
    std::fs::write(Path::new(&out).join("fonts.rs"), code).expect("fonts.rs 쓰기");
}
