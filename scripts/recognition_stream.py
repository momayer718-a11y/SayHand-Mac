"""Decode real PCM frames from the app's two streaming protocols, locally."""
import base64
from contextlib import contextmanager
import json
import threading
import time

from websockets.sync.server import serve

TEST_AUDIO="sayhand-synthetic-asr-fixture"

class StreamingASR:
    """One generated utterance. The server gets neither a target nor a transcript."""
    def __init__(self,peer):
        self.peer=peer
        self.finished=threading.Event()
        self.idle_refused=threading.Event()
        self.attempts=0
        self.lock=threading.Lock()

    def __call__(self,ws):
        with self.lock:
            self.attempts+=1
            number=self.attempts
        try:
            assert ws.request.headers["Authorization"]=="Bearer "+TEST_AUDIO
            if number==1:
                self.receive(ws)
            elif number==2 and self.peer.mode=="stream" and self.peer.clips:
                # The client may pre-connect once after the first peer closed.
                # Reject the *session* after accepting the WebSocket handshake.
                assert ws.request.path=="/v1/realtime?intent=transcription"
                assert json.loads(ws.recv(timeout=8))["type"]=="session.update"
                ws.send(json.dumps(dict(type="error",error=dict(code="unavailable",message="test session refused"))))
                self.idle_refused.set()
            else:
                # Bound the load even when a regressed client loops.
                time.sleep(.4)
                raise ValueError("Unexpected idle connection")
        except Exception as exc:
            self.peer.errors.append("audio "+type(exc).__name__)
        finally:
            if number==1:self.finished.set()

    def receive(self,ws):
        live=self.peer.mode=="live"
        hello=json.loads(ws.recv(timeout=15))
        session=hello["session"]
        def emit(kind,**details):
            ws.send(json.dumps(dict(type=kind,**details)))
        if live:
            assert ws.request.path=="/v1/live/sessions"
            assert hello["type"]=="session.start" and session["store"] is False
            assert session["model"]=="gpt-live-1.2"
            source=session["audio"]
            emit("session.started")
        else:
            assert ws.request.path=="/v1/realtime?intent=transcription"
            assert hello["type"]=="session.update"
            source=session["audio"]["input"]
            assert source["transcription"]["model"]=="gpt-live-transcribe"
        assert source["format"]==dict(type="audio/pcm",rate=24000)
        frames=n=last_active=0
        decoded=False
        busy=0.0
        item="audio-1"
        preview=""
        with self.peer.decoder.stream() as (append,finish):
            for message in ws:
                event=json.loads(message)
                kind=event["type"]
                if kind=="session.close" and live:
                    emit("session.closed",usage=dict(seconds=frames/25))
                    break
                if kind==("session.input_audio.append" if live else "input_audio_buffer.append"):
                    pcm=base64.b64decode(event["audio"],validate=True)
                    if live:assert len(pcm)==1920
                    frames+=1
                    if decoded:continue
                    n+=len(pcm)
                    assert n<=48000*12
                    start=time.monotonic()
                    partial = append(pcm, preview=not live and frames % 4 == 0)
                    busy+=time.monotonic()-start
                    if not live:
                        # A partial hypothesis may be revised. Send only
                        # append-only extensions. The final may still differ.
                        if partial and partial.startswith(preview) and partial != preview:
                            emit("conversation.item.input_audio_transcription.delta",
                                 item_id=item,delta=partial[len(preview):])
                            preview=partial
                        continue
                    if any(6<=b<250 for b in pcm[1::2]):last_active=frames
                    # Decide from the received signal alone. A 600 ms pause
                    # completes the one utterance in each live exercise.
                    if not last_active or frames-last_active<15:continue
                else:
                    assert not live and kind=="input_audio_buffer.commit" and not decoded
                    emit("input_audio_buffer.committed",item_id=item)
                start=time.monotonic()
                phrase=finish()
                busy+=time.monotonic()-start
                decoded=True
                self.peer.clips.append(dict(text=phrase,audio_ms=round(n/48),
                                            decode_ms=round(busy*1000),frames=frames))
                if live:
                    emit("session.input_transcript.delta",event_id=item,delta=phrase,end_ms=last_active*40)
                    answers=[dict(name=k,probability=1.0) for k in ("addressed","actionable")]
                    for _ in range(2):
                        emit("decision.event",source_event_id=item,event=dict(decision=dict(answers=answers)))
                else:
                    emit("conversation.item.input_audio_transcription.completed",item_id=item,transcript=phrase)
                    # End this connection, then reject automatic pre-warming.
                    break
        if not decoded:raise ValueError("No complete utterance")

@contextmanager
def audio_socket(peer):
    if peer.mode not in ("stream","live"):
        yield None
        return
    handler=StreamingASR(peer)
    with serve(handler,"127.0.0.1",0,compression=None,close_timeout=2) as server:
        worker=threading.Thread(target=server.serve_forever,daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.socket.getsockname()[1]}/v1"
        finally:
            server.shutdown()
            worker.join(timeout=4)
            if handler.attempts and not handler.finished.wait(8):
                raise RuntimeError("Local streaming recognition did not close")
            peer.connections=handler.attempts
            peer.idle_refused=handler.idle_refused.is_set()
