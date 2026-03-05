use anyhow::Context;
use crossbeam_channel::{Receiver, Sender, unbounded};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::thread;

#[derive(Debug, Clone, Copy)]
pub struct PtyDimensions {
    pub cols: u16,
    pub rows: u16,
}

pub struct PtyBridge {
    pub input_tx: Sender<Vec<u8>>,
    pub output_rx: Receiver<Vec<u8>>,
    resize_tx: Sender<PtyDimensions>,
}

impl PtyBridge {
    pub fn spawn(dim: PtyDimensions, term: &str, colorterm: &str) -> anyhow::Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                cols: dim.cols,
                rows: dim.rows,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open PTY")?;

        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
        let mut cmd = CommandBuilder::new(shell);
        cmd.env("TERM", term);
        cmd.env("COLORTERM", colorterm);

        let _child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn shell")?;

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let mut writer = pair
            .master
            .take_writer()
            .context("failed to get PTY writer")?;
        let master = pair.master;

        let (input_tx, input_rx) = unbounded::<Vec<u8>>();
        let (output_tx, output_rx) = unbounded::<Vec<u8>>();
        let (resize_tx, resize_rx) = unbounded::<PtyDimensions>();

        thread::spawn(move || {
            for bytes in input_rx {
                if writer.write_all(&bytes).is_err() {
                    break;
                }
            }
        });

        thread::spawn(move || {
            let mut buf = vec![0_u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if output_tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        thread::spawn(move || {
            for dim in resize_rx {
                let _ = master.resize(PtySize {
                    cols: dim.cols,
                    rows: dim.rows,
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }
        });

        Ok(Self {
            input_tx,
            output_rx,
            resize_tx,
        })
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.resize_tx.send(PtyDimensions { cols, rows });
    }
}
