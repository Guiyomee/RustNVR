//! Decodes one file of a backup with the recovery code:
//!
//! ```sh
//! RUSTNVR_RECOVERY_CODE=ABCD-… cargo run -p rustnvr-backup --example decode -- \
//!     backup/maison/videos/jardin/2026-12-31/20261231T101500.000Z.mp4.rnvr out.mp4
//! ```
//!
//! The code is read from the environment, never from the command line (it
//! would show in `ps`). Compression and encryption are told by the name
//! (`.zst`, `.rnvr`).

use std::io::{BufReader, BufWriter};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: RUSTNVR_RECOVERY_CODE=… decode <file> <output>");
        return ExitCode::from(2);
    };
    let encrypted = input.ends_with(".rnvr");
    let compressed = input.trim_end_matches(".rnvr").ends_with(".zst");
    let key = if encrypted {
        let Ok(code) = std::env::var("RUSTNVR_RECOVERY_CODE") else {
            eprintln!("set RUSTNVR_RECOVERY_CODE to the recovery code");
            return ExitCode::from(2);
        };
        match rustnvr_backup::MasterKey::from_recovery_code(&code) {
            Ok(k) => Some(k),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let enc = rustnvr_backup::Encoding {
        compress: compressed,
        key,
    };
    let result = std::fs::File::open(input)
        .map_err(rustnvr_backup::BlobError::Io)
        .and_then(|i| {
            let o = std::fs::File::create(output).map_err(rustnvr_backup::BlobError::Io)?;
            rustnvr_backup::decode(BufReader::new(i), BufWriter::new(o), &enc)
        });
    match result {
        Ok(n) => {
            println!("{n} bytes written to {output}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = std::fs::remove_file(output);
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
