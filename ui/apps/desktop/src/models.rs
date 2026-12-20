//! Fixed model revisions. Only a user selection may download. Incomplete
//! downloads never have names that the recognizer opens.
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use waja_app::views::voice::Model;
const ZIP: &str = "https://huggingface.co/yfyeung/icefall-asr-gigaspeech2-th-zipformer-2024-06-20/resolve/e33c75c3e75fd0830acec75bc41f4e5d711bbec9";
const LOMA: &str = "https://huggingface.co/lomasub/lomasub-open-onnx/resolve/dbddd3ea9c46022ef552192d2c35de3c7db7a1cf";
const VAD: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models";
type File = (&'static str, &'static str, &'static str, &'static str);
const DETECTOR: File = (
    "silero_vad.int8.onnx",
    VAD,
    "silero_vad.int8.onnx",
    "c36d490aff5ab924ca6c7aeec4d8f6bd3d22db6fa17611b9c5b17eae58ac3a20",
);
const THAI: &[File] = &[
    DETECTOR,
    (
        "tokens.txt",
        ZIP,
        "data/lang_bpe_2000/tokens.txt",
        "dd5fc99e7251a7dff28d459d812607c6dd4a3acfd248bdd8d869a5c251fc44f5",
    ),
    (
        "encoder.int8.onnx",
        ZIP,
        "exp/encoder-epoch-12-avg-5.int8.onnx",
        "9ceb14519103b854bafb41b952ac0aaedc037825c9d5aa991a8849f93d8cfc7d",
    ),
    (
        "decoder.int8.onnx",
        ZIP,
        "exp/decoder-epoch-12-avg-5.int8.onnx",
        "08c81d3be3d55c5b54094267785ca90ceb397d76c79c68250c63f136a088a187",
    ),
    (
        "joiner.int8.onnx",
        ZIP,
        "exp/joiner-epoch-12-avg-5.int8.onnx",
        "6ee983924b39ed7d5a57a57963daeaaeafcfc2095f0eae5bb0446fbba34842cf",
    ),
];
const WHISPER: &[File] = &[
    DETECTOR,
    (
        "tokens.txt",
        LOMA,
        "tokens.txt",
        "12ac9ded40445e34742114b62859ddbfe4c759b9a853c697f58ed1d18a82c7ae",
    ),
    (
        "encoder.int8.onnx",
        LOMA,
        "encoder.int8.onnx",
        "3c5eeb3fde0c90c3b2a6e3f14aa0e100e8e2c7c7cafcc48af07ac8767b6a1e2e",
    ),
    (
        "decoder.int8.onnx",
        LOMA,
        "decoder.int8.onnx",
        "2335e4a1ff1facc9140b9ee86f22223805c8ff47b31842059bff4a27ee75d5cd",
    ),
];
const DISK: &str = "เปิดโฟลเดอร์โมเดลไม่ได้ ตรวจพื้นที่ว่างและสิทธิ์เข้าถึง";
const BAD: &str = "ไฟล์โมเดลไม่ตรงกับค่า SHA-256 ที่กำหนด ลบไฟล์แล้ว กรุณาเลือกโมเดลอีกครั้ง";

fn check(path: &Path, sha: &str) -> Result<(), &'static str> {
    let out = Command::new("/usr/bin/shasum")
        .env_clear()
        .args(["-a", "256"])
        .arg(path)
        .output()
        .map_err(|_| DISK)?;
    if !out.status.success() {
        return Err(DISK);
    }
    if out.stdout.split(|c| *c == b' ').next() == Some(sha.as_bytes()) {
        return Ok(());
    }
    fs::remove_file(path).map_err(|_| DISK)?;
    Err(BAD)
}

pub fn prepare(dir: &Path, model: Model, download: bool) -> Result<bool, &'static str> {
    if download {
        fs::create_dir_all(dir).map_err(|_| DISK)?;
    }
    let files = match model {
        Model::Zipformer => THAI,
        Model::Lomasub => WHISPER,
    };
    for &(name, base, source, sha) in files {
        let path = dir.join(name);
        if path.is_file() {
            check(&path, sha)?;
            continue;
        }
        if !download {
            return Ok(false);
        }
        let partial = dir.join(format!("{name}.part"));
        if partial.is_symlink() {
            return Err(DISK);
        }
        let status = Command::new("/usr/bin/curl")
            .env_clear()
            .args([
                "-q",
                "-fsSL",
                "--proto",
                "=https",
                "--retry",
                "2",
                "--connect-timeout",
                "15",
                "--max-time",
                "900",
                "-C",
                "-",
                "-o",
            ])
            .arg(&partial)
            .arg(format!("{base}/{source}"))
            .stderr(Stdio::null())
            .status()
            .map_err(|_| DISK)?;
        if !status.success() {
            if status.code() == Some(33) {
                let _ = fs::remove_file(partial);
            }
            return Err("ดาวน์โหลดไม่สำเร็จ เลือกโมเดลเดิมเพื่อดาวน์โหลดต่อ");
        }
        check(&partial, sha)?;
        fs::rename(partial, path).map_err(|_| DISK)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_preparation_never_downloads_or_accepts_a_bad_file() {
        let temp = std::env::temp_dir().join(format!("waja-model-test-{}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        assert_eq!(prepare(&temp, Model::Zipformer, false), Ok(false));
        let path = temp.join(DETECTOR.0);
        fs::write(&path, "abc").unwrap();
        check(
            &path,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        )
        .unwrap();
        assert_eq!(prepare(&temp, Model::Lomasub, false), Err(BAD));
        assert!(!path.exists());
        fs::remove_dir(temp).unwrap();
    }
}
