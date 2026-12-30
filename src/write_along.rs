//! Writes down what is said while it is still being said, for what is said with a key held. Only OpenAI has a model for that. The connection
//! stays open from one press of the key to the next, since only the sound costs money.
use crate::audio::RATE;
use crate::config::{Transcribe, at};
use crate::key::Key;
use crate::ledger::Ledger;
use crate::level_meter::VOICE;
use crate::transcriber::speaks;
use anyhow::{Context, Result, bail};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const CONNECT: Duration = Duration::from_secs(8);
/// After the key was let go the last words take a moment. If they take longer than this, the recording is written down in another way.
const LAST_WORDS: Duration = Duration::from_secs(5);
/// Whoever has spoken so short a time ago will most likely do so again, so a connection that was lost is made anew at once.
const RECENT: Duration = Duration::from_secs(600);
/// A word begins more softly than anything that is noticed, so this much from before goes along.
const BEFORE: usize = RATE as usize * 3 / 10;
/// Of the silence before the first word no more than this is kept.
const SILENCE: usize = RATE as usize * 3;
/// Nobody answers for so long: the connection is dead, whatever it looks like.
const PING_EVERY: Duration = Duration::from_secs(15);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Order {
    sound: mpsc::UnboundedReceiver<Vec<i16>>,
    so_far: Box<dyn Fn(String) + Send + Sync>,
    done: oneshot::Sender<Result<Said>>,
    #[cfg(target_os = "macos")]
    lane: Option<tokio::sync::OwnedSemaphorePermit>,
}

#[derive(Default)]
struct Delivery {
    committed: AtomicBool,
    abandoned: AtomicBool,
}

/// What was said, and what is worth knowing about how it was written down.
pub struct Said {
    pub text: String,
    /// Between the last sound and the last words.
    pub ms: u64,
    pub seconds: f64,
    /// What the words had been before all of them were known, if that was something else.
    pub before: Option<String>,
}

/// The line to the model, for one sentence after another.
pub struct Along {
    orders: mpsc::UnboundedSender<Option<Order>>,
    // Reuse the warm connection normally. If its previous commit is
    // outstanding, a second press can already receive streaming captions.
    #[cfg(target_os = "macos")]
    overlap: Overlap,
}

#[cfg(target_os = "macos")]
struct Overlap {
    primary: std::sync::Arc<tokio::sync::Semaphore>,
    spare: std::sync::OnceLock<mpsc::UnboundedSender<Option<Order>>>,
    worker: Worker,
}

impl Along {
    pub fn new(to: Transcribe, key: Key, ledger: Ledger) -> Self {
        let (orders, rx) = mpsc::unbounded_channel();
        let worker = Worker { to, key, ledger };
        #[cfg(target_os = "macos")]
        let overlap = Overlap { primary: std::sync::Arc::new(tokio::sync::Semaphore::new(1)), spare: Default::default(), worker: worker.clone() };
        tokio::spawn(worker.run(rx));
        Self { orders, #[cfg(target_os = "macos")] overlap }
    }

    /// Open the connection ahead of the first word.
    pub fn warm(&self) {
        let _ = self.orders.send(None);
    }

    /// `sound` ends when the key is let go. `so_far` gets all the words up to here whenever there are new ones.
    pub async fn write(&self, sound: mpsc::UnboundedReceiver<Vec<i16>>, so_far: impl Fn(String) + Send + Sync + 'static) -> Result<Said> {
        let (done, said) = oneshot::channel();
        #[cfg(not(target_os = "macos"))]
        let orders = &self.orders;
        #[cfg(target_os = "macos")]
        let lane = self.overlap.primary.clone().try_acquire_owned().ok();
        #[cfg(target_os = "macos")]
        let orders = if lane.is_some() {
            &self.orders
        } else {
            self.overlap.spare.get_or_init(|| {
                let (tx, rx) = mpsc::unbounded_channel();
                tokio::spawn(self.overlap.worker.clone().run(rx));
                tx
            })
        };
        let _ = orders.send(Some(Order { sound, so_far: Box::new(so_far), done,
            #[cfg(target_os = "macos")]
            lane,
        }));
        said.await.context("转写已停止")?
    }
}

#[derive(Clone)]
struct Worker {
    to: Transcribe,
    key: Key,
    ledger: Ledger,
}

impl Worker {
    async fn run(self, mut orders: mpsc::UnboundedReceiver<Option<Order>>) {
        let (mut line, mut last): (Option<Socket>, Option<Instant>) = (None, None);
        loop {
            let order = tokio::select! {
                o = orders.recv() => match o {
                    Some(o) => o,
                    None => return,
                },
                _ = rest(line.as_mut()) => {
                    line = None;
                    // Spend at most one idle reconnect per explicit warm-up
                    // or utterance. A successful WebSocket handshake does
                    // not mean the service accepted the transcription session.
                    if last.take().is_some_and(|t| t.elapsed() < RECENT) {
                        line = self.connect().await.ok();
                    }
                    continue;
                }
            };
            last = Some(Instant::now());
            let Some(Order { mut sound, so_far, mut done,
                #[cfg(target_os = "macos")]
                lane: _lane,
            }) = order else {
                if line.is_none() {
                    line = self.connect().await.ok();
                }
                continue;
            };
            let (mut heard, mut seconds, kept) = (vec![], 0.0, line.is_some());
            let delivery = Delivery::default();
            let said = {
                let request = async {
                    let r = self.serve(&mut line, &mut sound, &mut heard, &mut seconds, &so_far, &delivery).await;
                    if r.is_ok() || !kept || delivery.abandoned.load(Ordering::Relaxed) {
                        return r;
                    }
                    // it had been there for a while, and may have been dead all the time
                    line = None;
                    delivery.committed.store(false, Ordering::Relaxed);
                    self.serve(&mut line, &mut sound, &mut heard, &mut seconds, &so_far, &delivery).await
                };
                tokio::pin!(request);
                tokio::select! {
                    r = &mut request => Some(r),
                    _ = done.closed() => {
                        // An on-device result can win after all audio was
                        // committed. Drain that reply without callbacks or
                        // retries. Keep the warm socket and route a simultaneous
                        // second press to the other lane. An unfinished
                        // recording is still canceled immediately.
                        delivery.abandoned.store(true, Ordering::Relaxed);
                        if cfg!(target_os = "macos") && delivery.committed.load(Ordering::Relaxed) {
                            tokio::time::timeout(Duration::from_millis(1500), request).await.ok()
                        } else {
                            None
                        }
                    }
                }
            };
            if seconds > 0.0 {
                self.ledger.charge("transcribe", seconds / 3600.0 * self.to.streaming_usd_per_hour, json!({"model": self.to.streaming_model, "seconds": seconds}));
            }
            if !matches!(said, Some(Ok(_))) {
                line = None;
            }
            if let Some(said) = said {
                let _ = done.send(said.map_err(|e| anyhow::anyhow!(self.key.redact(&format!("{e:#}")))));
            }
        }
    }

    fn session(&self) -> Value {
        let mut writes = json!({"model": self.to.streaming_model, "delay": self.to.streaming_delay});
        if !self.to.languages.is_empty() {
            writes["languages"] = json!(self.to.languages);
        }
        // one with a line break or such brackets would have the whole session refused
        let names: Vec<_> = self.to.keywords.iter().filter(|k| !k.trim().is_empty() && !k.contains(['<', '>', '\r', '\n'])).collect();
        if !names.is_empty() {
            writes["keywords"] = json!(names);
        }
        let input = json!({"format": {"type": "audio/pcm", "rate": RATE}, "transcription": writes, "turn_detection": null});
        json!({"type": "session.update", "session": {"type": "transcription", "audio": {"input": input}}})
    }

    async fn connect(&self) -> Result<Socket> {
        let mut req = at(&self.to.url, "realtime?intent=transcription").replacen("http", "ws", 1).into_client_request()?;
        req.headers_mut().insert("Authorization", self.key.bearer());
        let (mut ws, _) = tokio::time::timeout(CONNECT, crate::proxy::connect(req)).await.context("连接超时")?.context("连接失败")?;
        // Do not hold the small commit packet behind the final audio frame
        // while waiting for an ACK. Works through the configured tunnel too.
        #[cfg(target_os = "macos")]
        let _ = ws.get_ref().get_ref().set_nodelay(true);
        ws.send(Message::text(self.session().to_string())).await?;
        Ok(ws)
    }

    /// `heard`: all of it so far, for the case that it has to be told once more over another connection. `seconds`: what has to be paid for.
    async fn serve(&self, line: &mut Option<Socket>, sound: &mut mpsc::UnboundedReceiver<Vec<i16>>, heard: &mut Vec<i16>, seconds: &mut f64, so_far: &(dyn Fn(String) + Send + Sync), delivery: &Delivery) -> Result<Said> {
        if line.is_none() {
            *line = Some(self.connect().await?);
        }
        let ws = line.as_mut().expect("just made");
        let (mut told, mut open, mut ended) = (0, true, None);
        let before = *seconds;
        let (mut words, mut item) = (String::new(), None);
        loop {
            // nothing leaves this computer before somebody has said something
            if told == 0 && heard.len() > SILENCE && !speaks(heard) {
                heard.drain(..heard.len() - BEFORE);
            }
            if told < heard.len() && (told > 0 || speaks(heard)) {
                if told == 0 {
                    told = heard.iter().position(|s| s.unsigned_abs() as f32 / 32768.0 >= VOICE).unwrap_or(0).saturating_sub(BEFORE);
                }
                let bytes: Vec<u8> = heard[told..].iter().flat_map(|s| s.to_le_bytes()).collect();
                *seconds += (heard.len() - told) as f64 / RATE as f64;
                told = heard.len();
                let audio = base64::engine::general_purpose::STANDARD.encode(bytes);
                ws.send(Message::text(json!({"type": "input_audio_buffer.append", "audio": audio}).to_string())).await?;
            }
            if !open && ended.is_none() {
                if told == 0 {
                    return Ok(Said { text: String::new(), ms: 0, seconds: 0.0, before: None });
                }
                ws.send(Message::text(json!({"type": "input_audio_buffer.commit"}).to_string())).await?;
                ended = Some(Instant::now());
                delivery.committed.store(true, Ordering::Relaxed);
            }
            let e = tokio::select! {
                c = sound.recv(), if open => {
                    match c {
                        Some(c) => heard.extend(c),
                        None => open = false,
                    }
                    continue;
                }
                e = event(ws) => e?,
                _ = tokio::time::sleep_until((ended.unwrap_or_else(Instant::now) + LAST_WORDS).into()), if ended.is_some() => bail!("最后几个字没有等到"),
            };
            match e["type"].as_str().unwrap_or("") {
                "conversation.item.input_audio_transcription.delta" => {
                    words += e["delta"].as_str().unwrap_or("");
                    if !delivery.abandoned.load(Ordering::Relaxed) && (cfg!(target_os = "macos") || ended.is_none()) {
                        so_far(words.trim_start().into());
                    }
                }
                "input_audio_buffer.committed" => item = e["item_id"].as_str().map(String::from),
                "conversation.item.input_audio_transcription.completed" if ended.is_some() && item.as_deref().is_none_or(|i| e["item_id"] == i) => {
                    let text = e["transcript"].as_str().unwrap_or("").trim().to_string();
                    let was = Some(words.trim().to_string()).filter(|w| *w != text);
                    return Ok(Said { text, ms: ended.expect("just looked").elapsed().as_millis() as u64, seconds: *seconds - before, before: was });
                }
                "conversation.item.input_audio_transcription.failed" | "error" => bail!("{}", e["error"]),
                _ => {}
            }
        }
    }
}

/// The next thing it says.
async fn event(ws: &mut Socket) -> Result<Value> {
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(t))) => return Ok(serde_json::from_str(&t)?),
            Some(Ok(Message::Close(c))) => bail!("连接断开：{}", c.map(|c| c.reason.to_string()).unwrap_or_default()),
            Some(Ok(_)) => {}
            Some(Err(e)) => return Err(e.into()),
            None => bail!("连接断开"),
        }
    }
}

/// While nobody speaks somebody has to answer the server, and to notice when the connection is gone. Ends when it is.
async fn rest(line: Option<&mut Socket>) {
    let Some(ws) = line else { return std::future::pending().await };
    let (mut ping, mut alive) = (tokio::time::interval(PING_EVERY), Instant::now());
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if alive.elapsed() > PING_EVERY * 2 || ws.send(Message::Ping(Default::default())).await.is_err() {
                    return;
                }
            }
            m = ws.next() => match m {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                // a session that was refused says so here
                Some(Ok(Message::Text(t))) if serde_json::from_str::<Value>(&t).is_ok_and(|e| e["type"] == "error") => return,
                Some(Ok(_)) => alive = Instant::now(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Api, Budget, Price};
    use crate::transcriber::tests::{speech, to};
    use std::sync::{Arc, Mutex};

    /// Stands in for OpenAI. `script`: what each connection does, by its number; a sentence is "字" for every piece of sound that arrives.
    /// Gets back what was sent, without the sound, and how many samples each sentence had.
    async fn pretend(gone_after: impl Fn(usize) -> Option<usize> + Send + Sync + 'static) -> (String, mpsc::UnboundedReceiver<Value>) {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", server.local_addr().unwrap());
        let (tx, rx) = mpsc::unbounded_channel();
        let gone_after = Arc::new(gone_after);
        tokio::spawn(async move {
            for n in 0.. {
                let Ok((s, _)) = server.accept().await else { return };
                let (tx, gone_after) = (tx.clone(), gone_after.clone());
                tokio::spawn(async move {
                    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                    let _ = tx.send(json!({"connection": n}));
                    let (mut samples, mut words, mut sentences) = (0, String::new(), 0);
                    while let Some(Ok(m)) = ws.next().await {
                        let Message::Text(t) = m else { continue };
                        let e: Value = serde_json::from_str(&t).unwrap();
                        let mut say = vec![];
                        match e["type"].as_str().unwrap() {
                            "input_audio_buffer.append" => {
                                samples += base64::engine::general_purpose::STANDARD.decode(e["audio"].as_str().unwrap()).unwrap().len() / 2;
                                words.push('字');
                                say.push(json!({"type": "conversation.item.input_audio_transcription.delta", "item_id": format!("i{sentences}"), "delta": "字"}));
                            }
                            "input_audio_buffer.commit" => {
                                let _ = tx.send(json!({"sentence": samples}));
                                say.push(json!({"type": "input_audio_buffer.committed", "item_id": format!("i{sentences}")}));
                                say.push(json!({"type": "conversation.item.input_audio_transcription.completed", "item_id": format!("i{sentences}"), "transcript": format!("{words}。")}));
                                (samples, words, sentences) = (0, String::new(), sentences + 1);
                            }
                            _ => drop(tx.send(e)),
                        }
                        for s in say {
                            let _ = ws.send(Message::text(s.to_string())).await;
                        }
                        if gone_after(n) == Some(sentences) {
                            return;
                        }
                    }
                });
            }
        });
        (url, rx)
    }

    struct Desk {
        along: Along,
        ledger: Ledger,
        dir: std::path::PathBuf,
        so_far: Arc<Mutex<Vec<String>>>,
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn desk(name: &str, url: &str) -> Desk {
        let dir = std::env::temp_dir().join(format!("sayhand-along-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ledger = Ledger::open(&dir.join("costs.jsonl"), Budget::default(), Price::default()).unwrap();
        let to = Transcribe { streaming_model: "m-live".into(), ..to(Api::OpenAi, url) };
        Desk { along: Along::new(to, Key::fake("secret-key"), ledger.clone()), ledger, dir, so_far: Arc::default() }
    }

    impl Desk {
        async fn say(&self, sound: Vec<Vec<i16>>) -> Result<Said> {
            let ((tx, rx), all) = (mpsc::unbounded_channel(), self.so_far.clone());
            let said = self.along.write(rx, move |t| all.lock().unwrap().push(t));
            let talk = async {
                for s in sound {
                    tx.send(s).unwrap();
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
                drop(tx);
            };
            tokio::join!(said, talk).0
        }
    }

    #[tokio::test]
    async fn words_come_while_somebody_speaks_and_one_connection_is_enough() {
        let (url, mut got) = pretend(|_| None).await;
        let d = desk("one", &url);
        let s = d.say(vec![speech(0.5), speech(0.5), speech(0.5)]).await.unwrap();
        assert_eq!((s.text.as_str(), s.before.as_deref()), ("字字字。", Some("字字字")));
        assert_eq!(d.so_far.lock().unwrap()[..2], ["字", "字字"]);
        assert_eq!(got.recv().await.unwrap()["connection"], 0);
        let session = got.recv().await.unwrap();
        let input = &session["session"]["audio"]["input"];
        assert_eq!((&session["session"]["type"], &input["transcription"]["model"], &input["turn_detection"]), (&json!("transcription"), &json!("m-live"), &Value::Null));
        assert_eq!((&input["transcription"]["languages"], &input["transcription"]["keywords"]), (&json!(["zh", "en"]), &json!(["记事本"])));
        assert_eq!(got.recv().await.unwrap()["sentence"], RATE * 3 / 2);
        // the next sentence begins from nothing, and nobody connects again
        assert_eq!(d.say(vec![speech(0.5)]).await.unwrap().text, "字。");
        assert_eq!(got.recv().await.unwrap()["sentence"], RATE / 2);
        assert!((d.ledger.spent().0 - 2.0 * 3.6 / 3600.0).abs() < 1e-9, "by the second");
        // nothing was said, so nothing is sent and nothing has to be paid
        assert_eq!(d.say(vec![vec![0; RATE as usize * 4], vec![20; RATE as usize]]).await.unwrap().text, "");
        assert!(got.try_recv().is_err() && (d.ledger.spent().0 - 0.002).abs() < 1e-9);
        // of a long silence before the first word only the end goes along
        d.say(vec![vec![0; RATE as usize * 4], speech(0.5)]).await.unwrap();
        let n = got.recv().await.unwrap()["sentence"].as_u64().unwrap() as usize;
        assert!((RATE as usize / 2..RATE as usize).contains(&n), "{n}");
    }

    #[tokio::test]
    async fn a_refused_idle_reconnect_waits_for_the_next_utterance() {
        // The first peer closes after the sentence. The second completes
        // its handshake but closes as soon as it sees the session options.
        let (url, mut got) = pretend(|n| match n { 0 => Some(1), 1 => Some(0), _ => None }).await;
        let d = desk("idle-refusal", &url);
        assert_eq!(d.say(vec![speech(0.5)]).await.unwrap().text, "字。");
        let mut connections = vec![];
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let e = got.recv().await.unwrap();
                if let Some(n) = e["connection"].as_u64() {
                    connections.push(n);
                }
                if connections.len() == 2 && e["type"] == "session.update" {
                    break;
                }
            }
        }).await.expect("one idle reconnect");
        assert_eq!(connections, [0, 1]);
        assert!(tokio::time::timeout(Duration::from_millis(350), got.recv()).await.is_err(),
                "a failed idle reconnect must not start another one");
        assert_eq!(d.say(vec![speech(0.5)]).await.unwrap().text, "字。");
        assert_eq!(got.recv().await.unwrap()["connection"], 2);
        assert_eq!(got.recv().await.unwrap()["type"], "session.update");
        assert_eq!(got.recv().await.unwrap()["sentence"], RATE / 2);
    }

    #[tokio::test]
    async fn a_lost_connection_costs_no_words() {
        // the first one breaks off after a sentence, the second in the middle of one
        let (url, mut got) = pretend(|n| (n == 0).then_some(1)).await;
        let d = desk("lost", &url);
        assert_eq!(d.say(vec![speech(0.5)]).await.unwrap().text, "字。");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(d.say(vec![speech(0.5), speech(0.5)]).await.unwrap().text, "字字。");
        let all: Vec<_> = std::iter::from_fn(|| got.try_recv().ok()).filter_map(|e| e["connection"].as_u64()).collect();
        assert_eq!(all, [0, 1], "made anew before it was needed");
        // nobody there at all
        let d = desk("nobody", "http://127.0.0.1:1/v1");
        assert!(d.say(vec![speech(0.5)]).await.is_err() && d.ledger.spent().0 == 0.0);
    }

    #[tokio::test]
    async fn what_was_stopped_does_not_become_the_beginning_of_the_next_sentence() {
        let (url, _got) = pretend(|_| None).await;
        let d = desk("stopped", &url);
        let (tx, rx) = mpsc::unbounded_channel();
        {
            let said = d.along.write(rx, |_| ());
            tx.send(speech(0.5)).unwrap();
            assert!(tokio::time::timeout(Duration::from_millis(300), said).await.is_err());
        }
        assert_eq!(d.say(vec![speech(0.5)]).await.unwrap().text, "字。");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn mac_fast_hold_drains_only_a_committed_reply_and_reuses_its_socket() {
        use std::sync::atomic::AtomicUsize;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let d = desk("drain", &format!("http://{}/v1", server.local_addr().unwrap()));
        let (notify, mut commits) = mpsc::unbounded_channel();
        let release = Arc::new(tokio::sync::Notify::new());
        let count = Arc::new(AtomicUsize::new(0));
        let gate = release.clone();
        tokio::spawn(async move {
            for connection in 1.. {
                let Ok((s, _)) = server.accept().await else { break };
                let (notify, gate, count) = (notify.clone(), gate.clone(), count.clone());
                tokio::spawn(async move {
                    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                    while let Some(Ok(Message::Text(raw))) = ws.next().await {
                        let e: Value = serde_json::from_str(&raw).unwrap();
                        if e["type"] != "input_audio_buffer.commit" { continue; }
                        let n = count.fetch_add(1, Ordering::SeqCst);
                        notify.send((n, connection)).unwrap();
                        if n == 0 { gate.notified().await; }
                        for event in [
                            json!({"type":"input_audio_buffer.committed", "item_id":n}),
                            json!({"type":"conversation.item.input_audio_transcription.delta", "item_id":n, "delta":format!("{n}")}),
                            json!({"type":"conversation.item.input_audio_transcription.completed", "item_id":n, "transcript":format!("{n}")}),
                        ] {
                            if ws.send(Message::text(event.to_string())).await.is_err() { return; }
                        }
                    }
                });
            }
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            {
                let first = d.say(vec![speech(0.5)]);
                tokio::pin!(first);
                tokio::select! {
                    _ = first => panic!("unexpected early provider response"),
                    e = commits.recv() => assert_eq!(e, Some((0, 1))),
                }
            } // The local transcription won. The provider hasn't replied yet.
            assert_eq!(d.say(vec![speech(0.5)]).await.unwrap().text, "1");
            assert_eq!(commits.recv().await, Some((1, 2)));
            release.notify_one();
            // The primary lane is released only after old events are consumed.
            drop(d.along.overlap.primary.acquire().await.unwrap());
            assert_eq!(d.say(vec![speech(0.5)]).await.unwrap().text, "2");
            assert_eq!(commits.recv().await, Some((2, 1)));
            assert_eq!(*d.so_far.lock().unwrap(), ["1", "2"]);
        }).await.expect("no blocked second press");
    }
}
