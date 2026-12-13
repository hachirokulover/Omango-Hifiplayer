"""Generate deterministic 24-bit / 96 kHz stereo audio for Omango-Hifiplayer."""
import math
from pathlib import Path
import sys
import wave

destination = Path(sys.argv[1] if len(sys.argv) > 1 else "test-data")
destination.mkdir(parents=True, exist_ok=True)
rate = 96000
data = bytearray()
for frame in range(rate * 3):
    for frequency, amplitude in ((997, 0.25), (1499, 0.2)):
        sample = int(math.sin(2 * math.pi * frequency * frame / rate) * amplitude * (2**23 - 1))
        data.extend(sample.to_bytes(3, "little", signed=True))
path = destination / "reference-24bit-96k.wav"
with wave.open(str(path), "wb") as output:
    output.setparams((2, 3, rate, 0, "NONE", "not compressed"))
    output.writeframes(data)
print(path)

# pip install soundfile
import soundfile as sf
pcm, rate = sf.read(path, dtype="int32")
sf.write(path.with_suffix(".flac"), pcm, rate, subtype="PCM_24")
