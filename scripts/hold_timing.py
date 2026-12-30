"""Score one simulated press by event order, never by reading transcript text."""


def hold_report(events):
    """Check the real key-down to key-up path without retaining any speech."""
    def positions(name):
        return [i for i, e in enumerate(events) if e.get("ev") == name]

    start, release, submit = (positions(k) for k in ("talk", "hold_release", "hold_submitted"))
    report = {"one_release_one_submission": False, "preview_while_held": False}
    if not all(len(p) == 1 for p in (start, release, submit)):
        return report
    down, up, sent = start[0], release[0], submit[0]
    identifier = events[down].get("id")
    if identifier is None or any(events[i].get("id") != identifier for i in (up, sent)):
        return report
    partials = [i for i in positions("hold_partial") if down < i < sent
                and events[i].get("id") == identifier]
    previews = [i for i in partials if i < up and events[i].get("held") is True]
    early = any(e.get("ev") in {"said", "said_so_far", "ask", "call", "sim"} for e in events[:sent])
    # A click on an inert area is still an attempt, but doesn't change the
    # simulator. Never time the first state change from an unmatched action.
    moves = [i for i in positions("sim") if i > sent and events[i].get("to") is not None]
    calls = [i for i in positions("call") if i > sent]
    asks = [i for i in positions("ask") if i > sent]
    voices = [i for i in positions("hold_voice") if down < i < up and events[i].get("id") == identifier]
    dispatched = [i for i in positions("hold_dispatch") if i > sent]
    checked = [i for i in positions("hold_checked") if up < i < sent and events[i].get("id") == identifier]
    report.update(
        one_release_one_submission=down < up < sent and not early and len(positions("said")) == 1,
        preview_while_held=bool(previews),
        preview_source=events[previews[0]].get("source") if previews else None,
        voice_to_preview_ms=events[previews[0]]["t"] - events[voices[0]]["t"] if previews and voices else None,
        local_final=bool(events[sent].get("local")),
        local_agreement=events[checked[0]]["agree"] if checked else None,
        release_to_checked_ms=events[checked[0]]["t"] - events[up]["t"] if checked else None,
        direct_app=bool(positions("hold_direct")),
        release_to_request_ms=events[asks[0]]["t"] - events[up]["t"] if asks else None,
        release_to_dispatch_ms=events[dispatched[0]]["t"] - events[up]["t"] if dispatched else None,
        first_partial_ms=events[partials[0]]["t"] - events[down]["t"] if partials else None,
        first_preview_ms=events[previews[0]]["t"] - events[down]["t"] if previews else None,
        held_ms=events[up]["t"] - events[down]["t"],
        release_to_submit_ms=events[sent]["t"] - events[up]["t"],
        release_to_first_call_ms=events[calls[0]]["t"] - events[up]["t"] if calls else None,
        release_to_first_change_ms=events[moves[0]]["t"] - events[up]["t"] if moves else None,
    )
    return report
