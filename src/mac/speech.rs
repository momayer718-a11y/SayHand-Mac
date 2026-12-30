//! Low-latency push-to-talk. The two decoders receive copies of the same
//! already-captured packets. Neither owns a microphone or a desktop capability.
//! An overloaded or broken local path may lose eligibility, never audio on
//! the ordinary path. Nothing here can submit a task or post input events.
use crate::{agent::Ev, audio, log::Log};
use serde_json::json;
use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot},
    time::timeout,
};

const START: u32 = u32::MAX - 1;
const CANCEL: u32 = u32::MAX;
const END: u32 = 0;
const PACKETS: usize = 125; // five seconds, including a cold launch

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Decoder {
    Mandarin,
    Bilingual,
}

impl Decoder {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Mandarin => "zh",
            Self::Bilingual => "both",
        }
    }
}

pub(crate) struct Words {
    pub decoder: Decoder,
    pub text: String,
    pub complete: bool,
}

struct Job {
    id: u64,
    audio: mpsc::Receiver<Packet>,
}

enum Packet {
    Data(Vec<i16>),
    End,
}

#[derive(Clone, Default)]
pub(crate) struct Pool(Vec<mpsc::Sender<Job>>);

impl Pool {
    pub(crate) fn bundled() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        #[cfg(test)]
        let exe = match std::env::var_os("SAYHAND_TEST_BUNDLE") {
            Some(path) => PathBuf::from(path).join("Contents/MacOS/sayhand"),
            None => exe,
        };
        let mac = exe.parent()?;
        let root = mac.parent()?;
        if mac.file_name()? != "MacOS"
            || root.file_name()? != "Contents"
            || root.parent()?.extension()? != "app"
        {
            return None;
        }
        let worker = mac.join("sayhand-speech");
        (worker.is_file() && !worker.is_symlink()).then(|| root.to_owned())
    }

    pub(crate) async fn load(tx: mpsc::UnboundedSender<Ev>, log: Log, simulation: bool) -> Self {
        let Some(root) = Self::bundled() else {
            return Self::default();
        };
        let mut pool = Self::default();
        let mut waits = Vec::new();
        for decoder in [Decoder::Mandarin, Decoder::Bilingual] {
            let (send, recv) = mpsc::channel(4);
            let (ready, wait) = oneshot::channel();
            tokio::spawn(run(
                root.clone(),
                decoder,
                tx.clone(),
                log.clone(),
                ready,
                recv,
            ));
            pool.0.push(send);
            waits.push(wait);
        }
        // A WAV simulator presses its key immediately at launch. Allow it
        // to reproduce an idle, already-open app. Never delay a real key.
        if simulation {
            for wait in waits {
                let _ = wait.await;
            }
        }
        pool
    }

    pub(crate) fn begin(&self, id: u64) -> Feed {
        Feed(
            self.0
                .iter()
                .filter_map(|worker| {
                    let (packets, audio) = mpsc::channel(PACKETS);
                    worker.try_send(Job { id, audio }).ok().map(|_| packets)
                })
                .collect(),
        )
    }
}

pub(crate) struct Feed(Vec<mpsc::Sender<Packet>>);

impl Feed {
    pub(crate) fn push(&mut self, chunk: &[i16]) {
        if chunk.is_empty() || chunk.len() > audio::CHUNK {
            self.0.clear();
            return;
        }
        // Dropping a sender is cancellation, never an implicit End. Do
        // not recover from missing packets by accepting a shorter sentence.
        self.0
            .retain(|to| to.try_send(Packet::Data(chunk.to_vec())).is_ok());
    }

    pub(crate) fn finish(self) {
        for to in self.0 {
            let _ = to.try_send(Packet::End);
        }
    }
}

struct Pipe {
    _child: Child,
    input: ChildStdin,
    output: ChildStdout,
}

impl Pipe {
    async fn spawn(root: &Path, decoder: Decoder) -> io::Result<Self> {
        let mut child = Command::new(root.join("MacOS/sayhand-speech"))
            .env_clear()
            .current_dir(root.join("Resources/Speech").join(decoder.name()))
            .arg(decoder.name())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut s = Self {
            input: child.stdin.take().unwrap(),
            output: child.stdout.take().unwrap(),
            _child: child,
        };
        if timeout(Duration::from_secs(12), s.read()).await?? != "SH1" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(s)
    }

    async fn read(&mut self) -> io::Result<String> {
        let len = self.output.read_u32_le().await? as usize;
        if len > 65536 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; len];
        self.output.read_exact(&mut bytes).await?;
        String::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData.into())
    }

    async fn frame(&mut self, code: u32, pcm: &[i16]) -> io::Result<String> {
        timeout(Duration::from_secs(3), async {
            let mut bytes = Vec::with_capacity(4 + pcm.len() * 2);
            bytes.extend_from_slice(&code.to_le_bytes());
            for s in pcm {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            self.input.write_all(&bytes).await?;
            self.read().await
        })
        .await?
    }

    async fn decode(
        &mut self,
        mut job: Job,
        decoder: Decoder,
        tx: &mpsc::UnboundedSender<Ev>,
    ) -> io::Result<()> {
        self.frame(START, &[]).await?;
        while let Some(packet) = job.audio.recv().await {
            let (complete, text) = match packet {
                Packet::Data(pcm) => (false, self.frame(pcm.len() as u32, &pcm).await?),
                Packet::End => (true, self.frame(END, &[]).await?),
            };
            if !text.trim().is_empty() {
                let _ = tx.send(Ev::LocalSpeech(
                    job.id,
                    Words {
                        decoder,
                        text,
                        complete,
                    },
                ));
            }
            if complete {
                return Ok(());
            }
        }
        self.frame(CANCEL, &[]).await?;
        Ok(())
    }
}

async fn run(
    root: PathBuf,
    decoder: Decoder,
    tx: mpsc::UnboundedSender<Ev>,
    log: Log,
    ready: oneshot::Sender<()>,
    mut jobs: mpsc::Receiver<Job>,
) {
    let start = Instant::now();
    let mut pipe = Pipe::spawn(&root, decoder).await.ok();
    log.ev(
        "hold_decoder",
        json!({"name":decoder.name(), "ready":pipe.is_some(),
                                     "ms":start.elapsed().as_millis()}),
    );
    let _ = ready.send(());
    while let Some(job) = jobs.recv().await {
        if pipe.is_none() {
            pipe = Pipe::spawn(&root, decoder).await.ok();
        }
        if let Some(engine) = pipe.as_mut()
            && engine.decode(job, decoder, &tx).await.is_err()
        {
            log.ev("hold_decoder_lost", json!({"name":decoder.name()}));
            pipe = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mac_overloaded_local_decoder_cannot_finalize_a_truncated_command() {
        let (tx, mut jobs) = mpsc::channel(1);
        let pool = Pool(vec![tx]);
        let mut feed = pool.begin(7);
        let mut job = jobs.recv().await.unwrap();
        for _ in 0..=PACKETS {
            feed.push(&[100; audio::CHUNK]);
        }
        feed.finish();
        let mut count = 0;
        while let Some(packet) = job.audio.recv().await {
            assert!(matches!(packet, Packet::Data(_)));
            count += 1;
        }
        assert_eq!(count, PACKETS);
        pool.begin(8).finish();
        let mut next = jobs.recv().await.unwrap();
        assert_eq!(next.id, 8);
        assert!(matches!(next.audio.recv().await, Some(Packet::End)));
    }
}
