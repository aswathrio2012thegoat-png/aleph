// Multi-track procedural video & audio timeline -> emits animated .gif, .wav, and interactive HTML NLE studio

video "AlephLaunch" {
  width: 240
  height: 135
  fps: 10
  duration: 4.0

  track main {
    clip "intro" from 0.0 to 2.0 {
      bg: gradient("#090f24", "#1e3a8a")
      shape: orbit_rings(color: "#38bdf8", speed: 1.6)
      text: "ALEPH 0.1"
      transition: wipe_right(0.5)
    }
    clip "proof" from 2.0 to 4.0 {
      bg: gradient("#140b29", "#5b21b6")
      shape: wave_grid(color: "#a78bfa", freq: 2.2)
      text: "PROVED!"
      transition: crossfade(0.5)
    }
  }

  audio {
    tone(freq: 220, start: 0.0, dur: 2.0, wave: "sine", gain: 0.22)
    tone(freq: 330, start: 1.4, dur: 2.4, wave: "triangle", gain: 0.20)
    tone(freq: 440, start: 2.0, dur: 2.0, wave: "sine", gain: 0.20)
  }
}
