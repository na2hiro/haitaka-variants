//! Feature export for fine-tuning TuyouraOu11 micro (`scripts/sfnn_finetune.py`).
//!
//! Each packed 72-byte training record becomes one fixed-size row of the SFNN
//! transformer rows computed by the production evaluator, so the trainer never
//! reimplements the K+A2 geometry or the progress buckets.
//!
//! Row layout (little endian, `ROW_BYTES` bytes):
//! `score:i16 ply:u16 stm:u8 bucket:u8 result:i8 pad:u8 eval:i32` followed by
//! 42 u16 Black-perspective rows and 42 u16 White-perspective rows. `eval` is the
//! loaded model's static evaluation (side to move), used to check the trainer's
//! integer forward pass.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use haitaka::Color;
use haitaka_wasm::sfnn::{MICRO_ARCH, SFNN_ACTIVE_ROWS, SfnnModel};

use crate::dataset::{PACKED_SFEN_BYTES, unpack_board_from_training};

const RECORD_BYTES: usize = 72;
pub const ROW_BYTES: usize = 12 + 2 * 2 * SFNN_ACTIVE_ROWS;

pub fn export(input: &Path, output: &Path, sfnn_dir: &Path) -> Result<u64> {
    let nn = fs::read(sfnn_dir.join("nn.bin")).context("read nn.bin")?;
    let progress = fs::read(sfnn_dir.join("progress.bin")).context("read progress.bin")?;
    let model = SfnnModel::from_bytes(&nn, &progress, MICRO_ARCH)
        .map_err(|e| anyhow::anyhow!("load SFNN: {e}"))?;
    let bytes = fs::read(input).with_context(|| format!("read {}", input.display()))?;
    ensure!(
        bytes.len() % RECORD_BYTES == 0,
        "{} is not a whole number of records",
        input.display()
    );
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut writer = BufWriter::new(File::create(output)?);
    let (mut rows, mut skipped) = (0u64, 0u64);
    let mut first_skip: Option<String> = None;
    for record in bytes.chunks_exact(RECORD_BYTES) {
        let packed: &[u8; PACKED_SFEN_BYTES] = record[..PACKED_SFEN_BYTES].try_into()?;
        let board = match unpack_board_from_training(packed) {
            Ok(board) => board,
            Err(e) => {
                skipped += 1;
                first_skip.get_or_insert_with(|| e.to_string());
                continue;
            }
        };
        let inputs = model.training_inputs(&board);
        let mut row = Vec::with_capacity(ROW_BYTES);
        row.extend_from_slice(&record[64..66]); // score
        row.extend_from_slice(&record[68..70]); // ply
        row.push(u8::from(board.side_to_move() == Color::White));
        row.push(inputs.bucket);
        row.push(record[70]); // result
        row.push(0);
        row.extend_from_slice(&inputs.eval_cp.to_le_bytes());
        for perspective in &inputs.rows {
            for &r in perspective {
                row.extend_from_slice(&r.to_le_bytes());
            }
        }
        debug_assert_eq!(row.len(), ROW_BYTES);
        writer.write_all(&row)?;
        rows += 1;
    }
    writer.flush()?;
    ensure!(
        skipped * 1000 <= rows + skipped,
        "{skipped} of {} records do not decode (over 0.1%); first: {}",
        rows + skipped,
        first_skip.unwrap_or_default()
    );
    eprintln!(
        "exported {rows} SFNN rows ({ROW_BYTES} bytes each, {skipped} skipped) to {}",
        output.display()
    );
    Ok(rows)
}
