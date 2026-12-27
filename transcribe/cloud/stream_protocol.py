"""Provider wire formats for a single explicit recording. Previews always replace."""
from array import array
import base64
import json
import math
import sys
from urllib.parse import urlencode


class ProtocolError(RuntimeError):
    pass


def string(value):
    if not isinstance(value, str):
        raise ProtocolError("Invalid transcript field")
    return value


def packet(data):
    return json.dumps(data, separators=(",", ":"))


def resample(pcm):
    """16 kHz PCM16 to 24 kHz. Two samples become three with linear interpolation."""
    samples = array("h", pcm)
    if sys.byteorder != "little":
        samples.byteswap()
    out = array("h")
    for i in range(0, len(samples), 2):
        a = samples[i]
        b = samples[min(i + 1, len(samples) - 1)]
        c = samples[min(i + 2, len(samples) - 1)]
        out.extend((a, (a + 2*b) // 3, (2*b + c) // 3))
    if len(samples) % 2:
        out.pop()
    if sys.byteorder != "little":
        out.byteswap()
    return out.tobytes()


class Stream:
    initial = ready = None
    commit_ack = None
    paced = False

    def __init__(self):
        self.text = ""

    def audio(self, pcm):
        return pcm


class Soniox(Stream):
    url = "wss://stt-rt.soniox.com/transcribe-websocket"
    end = (packet({"type": "finalize"}), "")

    def __init__(self, model, language):
        super().__init__()
        hints = {} if language == "auto" else {"language_hints": [language]}
        self.initial = packet(dict(model=model, audio_format="pcm_s16le", sample_rate=16000,
                                   num_channels=1, enable_endpoint_detection=False, **hints))
        self.final, self.draft = "", ""

    def update(self, event):
        if event.get("tokens"):
            draft = []
            for token in event["tokens"]:
                part = string(token["text"])
                if part in ("<fin>", "<end>"):
                    continue
                if token.get("is_final") is True:
                    self.final += part
                elif token.get("is_final") is False:
                    draft.append(part)
                else:
                    raise ProtocolError("Soniox omitted token state")
            self.draft = "".join(draft)
            self.text = (self.final + self.draft).strip()
        if event.get("finished") is True:
            if self.draft:
                raise ProtocolError("Soniox ended with unfinished words")
            return True
        return False


class AssemblyAI(Stream):
    paced = True
    ready = "Begin"
    end = (packet({"type": "ForceEndpoint"}), packet({"type": "Terminate"}))

    def __init__(self, model, language):
        super().__init__()
        params = dict(speech_model=model, encoding="pcm_s16le", sample_rate=16000)
        if language != "auto" and not model.startswith("universal-streaming-"):
            params["language_codes"] = packet([language])
        self.url = "wss://streaming.assemblyai.com/v3/ws?" + urlencode(params)
        self.turns = {}

    def update(self, event):
        if event.get("type") == "Turn":
            number = event["turn_order"]
            if type(number) is not int or number < 0:
                raise ProtocolError("Invalid AssemblyAI turn order")
            self.turns[number] = (string(event["transcript"]).strip(), event.get("end_of_turn") is True)
            self.text = " ".join(self.turns[k][0] for k in sorted(self.turns) if self.turns[k][0])
        if event.get("type") == "Termination":
            if not all(closed or not text for text, closed in self.turns.values()):
                raise ProtocolError("AssemblyAI ended with an unfinished turn")
            return True
        return False


class Grok(Stream):
    paced = True
    ready = "transcript.created"
    end = (packet({"type": "audio.done"}),)

    def __init__(self, model, language):
        super().__init__()
        params = dict(model=model, encoding="pcm", sample_rate=16000, interim_results="true")
        if language != "auto":
            params["language"] = language
        self.url = "wss://api.x.ai/v1/stt?" + urlencode(params)
        self.parts = {}
        self.draft = ""

    @staticmethod
    def word_range(event):
        words = event.get("words")
        if not words:
            return None
        first, last = words[0]["start"], words[-1]["end"]
        if (any(type(value) not in (int, float) or not math.isfinite(value)
                for value in (first, last)) or not 0 <= first < last):
            raise ProtocolError("Invalid Grok word timestamps")
        return first, last

    def update(self, event):
        if event.get("type") == "transcript.partial":
            start = event["start"]
            if type(start) not in (int, float) or not math.isfinite(start) or start < 0:
                raise ProtocolError("Invalid Grok timestamp")
            part = string(event["text"]).strip()
            # One utterance-final result can replace several chunk-final
            # results. Use time ranges so deliberate repetition survives.
            if event.get("is_final") is True:
                span = self.word_range(event)
                utterance = event.get("speech_final") is True
                if utterance or not span:
                    duration = event.get("duration")
                    if (type(duration) not in (int, float) or not math.isfinite(duration)
                            or duration < 0 or (part and duration == 0)):
                        raise ProtocolError("Invalid Grok duration")
                    end = round(start + duration, 6)
                    # Words may be absent. Only a revision covering the whole
                    # known audio interval can then replace this chunk.
                    span = span or (start, end)
                if utterance:
                    for previous in tuple(self.parts):
                        previous_text, earlier = self.parts[previous]
                        if start <= previous < end:
                            if previous_text and earlier[1] > max(end, span[1]):
                                raise ProtocolError("Ambiguous Grok utterance boundary")
                            del self.parts[previous]
                        elif previous < start:
                            # Utterance boundaries can move slightly when
                            # the recognizer revises its first chunk.
                            if previous_text and earlier[1] > start:
                                if span[0] <= earlier[0] and earlier[1] <= span[1]:
                                    del self.parts[previous]
                                else:
                                    raise ProtocolError("Ambiguous Grok utterance boundary")
                self.parts[start] = part, span
                self.draft = ""
            elif event.get("is_final") is False:
                self.draft = part
            else:
                raise ProtocolError("Grok omitted transcript state")
            self.text = " ".join(filter(None, (self.confirmed(), self.draft)))
        if event.get("type") == "transcript.done":
            # An empty flush is common. For a nonempty flush, trust the
            # audio positions alone. A speaker may repeat a whole phrase.
            last = string(event["text"]).strip()
            confirmed = self.confirmed()
            if last:
                if confirmed:
                    span = self.word_range(event)
                    for start, (text, previous) in tuple(self.parts.items()):
                        if not text:
                            continue
                        if not span or not previous:
                            raise ProtocolError("Ambiguous Grok final transcript")
                        if span[0] <= previous[0] and previous[1] <= span[1]:
                            del self.parts[start]
                        elif previous[1] > span[0]:
                            raise ProtocolError("Overlapping Grok final transcript")
                self.text = " ".join(filter(None, (self.confirmed(), last)))
            elif self.draft:
                raise ProtocolError("Grok ended with unfinished words")
            else:
                self.text = confirmed
            return True
        return False

    def confirmed(self):
        return " ".join(self.parts[k][0] for k in sorted(self.parts) if self.parts[k][0])


class OpenAI(Stream):
    url = "wss://api.openai.com/v1/realtime?intent=transcription"
    ready = "session.updated"
    commit_ack = "input_audio_buffer.committed"
    end = (packet({"type": "input_audio_buffer.commit"}),)
    prefix = "conversation.item.input_audio_transcription."

    def __init__(self, model, language):
        super().__init__()
        transcribe = {"model": model}
        if language != "auto":
            if model in ("gpt-live-transcribe", "gpt-transcribe"):
                transcribe["languages"] = [language]
            else:
                transcribe["language"] = language
        if model == "gpt-live-transcribe":
            transcribe["delay"] = "low"
        source = {"format": {"type": "audio/pcm", "rate": 24000},
                  "transcription": transcribe, "turn_detection": None}
        self.initial = packet({"type": "session.update", "session": {
            "type": "transcription", "audio": {"input": source}}})
        self.item = self.committed = None

    def audio(self, pcm):
        return packet({"type": "input_audio_buffer.append",
                       "audio": base64.b64encode(resample(pcm)).decode("ascii")})

    def update(self, event):
        kind = event.get("type")
        if kind == self.prefix + "failed":
            raise ProtocolError("OpenAI could not transcribe the recording")
        if kind not in (self.commit_ack, self.prefix + "delta", self.prefix + "completed"):
            return False
        item = string(event["item_id"])
        if not item or (self.item is not None and self.item != item):
            raise ProtocolError("Unexpected OpenAI transcription item")
        self.item = item
        if kind == self.commit_ack:
            self.committed = item
        elif kind == self.prefix + "delta":
            self.text += string(event["delta"])
        elif kind == self.prefix + "completed":
            if self.committed != item:
                raise ProtocolError("OpenAI completed an uncommitted turn")
            self.text = string(event["transcript"]).strip()
            return True
        return False


ADAPTERS = {"soniox": Soniox, "assemblyai": AssemblyAI, "xai": Grok, "openai": OpenAI}
