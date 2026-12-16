use super::*;
use std::io::BufWriter;

pub(super) fn read_lines(stream: impl Read, source: &'static str, output: mpsc::SyncSender<Line>) {
    let mut reader = BufReader::new(stream);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        const LIMIT: u64 = 16 * 1024;
        match (&mut reader).take(LIMIT).read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {
                if bytes.len() == LIMIT as usize && bytes.last() != Some(&b'\n') {
                    // Drain a single oversized record without parsing its suffix as evidence.
                    if reader.skip_until(b'\n').is_err() {
                        break;
                    }
                    bytes.extend_from_slice(b" [truncated]");
                }
                let text = String::from_utf8_lossy(&bytes)
                    .trim_end_matches(['\n', '\r'])
                    .to_owned();
                if output.send(Line { source, text }).is_err() {
                    break;
                }
            }
            Err(error) => {
                let _ = output.send(Line {
                    source,
                    text: format!("Reading process output: {error}"),
                });
                break;
            }
        }
    }
}

pub(crate) struct Output {
    pub(super) installation: crate::instance::Installation,
    pub(super) app: AppHandle,
    pub(super) log: BufWriter<File>,
    pub(super) status: Status,
    pub(super) history: Arc<Mutex<crate::diagnostics::History>>,
}

fn write_log_batch(log: &mut BufWriter<impl Write>, lines: &[Line]) {
    for line in lines {
        let _ = writeln!(log, "[{}] {}", line.source, line.text);
    }
    // Make even a single crash line visible before the UI receives the batch.
    let _ = log.flush();
}

impl Output {
    pub(crate) fn message(&mut self, message: impl Into<String>) {
        self.status.message = message.into();
        let _ = self.app.emit("process-status", &self.status);
    }

    pub(super) fn lines(&mut self, lines: &[Line]) {
        write_log_batch(&mut self.log, lines);
        let events: Vec<_> = lines
            .iter()
            .map(|line| {
                crate::diagnostics::LogEvent::new(line, self.status.kind, self.status.failed)
            })
            .collect();
        self.history
            .lock()
            .unwrap()
            .record(&events, self.status.crash.as_ref());
        let _ = self.app.emit("process-log", &events);
    }

    pub(crate) fn note(&mut self, text: impl Into<String>) {
        self.lines(&[Line {
            source: "launcher",
            text: text.into(),
        }]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_batches_are_visible_without_dropping_the_writer() {
        let mut log = BufWriter::with_capacity(32, Vec::new());
        let lines = [
            Line {
                source: "stdout",
                text: "Café".into(),
            },
            Line {
                source: "stderr",
                text: String::new(),
            },
        ];
        write_log_batch(&mut log, &lines);
        assert_eq!(log.get_ref(), "[stdout] Café\n[stderr] \n".as_bytes());

        let long = "x".repeat(16 * 1024);
        let line = Line {
            source: "launcher",
            text: long.clone(),
        };
        write_log_batch(&mut log, &[line]);
        assert_eq!(
            log.get_ref(),
            format!("[stdout] Café\n[stderr] \n[launcher] {long}\n").as_bytes()
        );
    }
}
