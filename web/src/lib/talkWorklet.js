// Audio worklet of « Parler » (talking through a camera): turns the
// microphone, at the rate of the audio context (44.1 or 48 kHz), into 16-bit
// mono samples at 8 kHz, posted 20 ms (160 samples) at a time. Each output
// sample is the mean of the input samples it covers: a simple low-pass that
// keeps the voice clear on the camera's G.711 loudspeaker.
//
// Plain JavaScript loaded by `audioWorklet.addModule` from this server
// (the content security policy allows scripts from 'self' only).

const RATE = 8000
const PACKET = 160

class TalkProcessor extends AudioWorkletProcessor {
  constructor() {
    super()
    // `sampleRate` is a global of the worklet scope.
    this.step = sampleRate / RATE
    this.sum = 0
    this.count = 0
    this.position = 0
    this.out = new Int16Array(PACKET)
    this.filled = 0
  }

  process(inputs) {
    const channel = inputs[0] && inputs[0][0]
    if (!channel) return true
    for (let i = 0; i < channel.length; i++) {
      this.sum += channel[i]
      this.count += 1
      this.position += 1
      if (this.position >= this.step) {
        this.position -= this.step
        const mean = this.sum / this.count
        this.sum = 0
        this.count = 0
        const clipped = Math.max(-1, Math.min(1, mean))
        this.out[this.filled++] = clipped < 0 ? clipped * 0x8000 : clipped * 0x7fff
        if (this.filled === PACKET) {
          this.port.postMessage(this.out.buffer, [this.out.buffer])
          this.out = new Int16Array(PACKET)
          this.filled = 0
        }
      }
    }
    return true
  }
}

registerProcessor('rustnvr-talk', TalkProcessor)
