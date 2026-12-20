
(function (global) {
  'use strict';

  const finite = (v, fallback = 0) => {
    const n = Number(v);
    return Number.isFinite(n) ? n : fallback;
  };
  const clamp = (v, lo, hi, fallback = 0) => Math.max(lo, Math.min(hi, finite(v, fallback)));

  const MAX_HLS_MEDIA_RECOVERIES = 2;
  const activeHlsByMediaEl = new WeakMap();
  const directSrcListenerBound = new WeakSet();

  function installHlsSafetyGuards(HlsCtor) {
    if (!HlsCtor || !HlsCtor.prototype || HlsCtor.prototype.__jeemGuarded) return;
    const proto = HlsCtor.prototype;
    proto.__jeemGuarded = true;

    const origLoadSource = proto.loadSource;
    const origAttachMedia = proto.attachMedia;
    const origRecoverMediaError = proto.recoverMediaError;
    const origDestroy = proto.destroy;

    if (typeof origLoadSource === 'function') {
      proto.loadSource = function (url) {
        this._jeemMediaRecoverCount = 0;
        this._jeemDestroyed = false;
        return origLoadSource.apply(this, arguments);
      };
    }

    if (typeof origAttachMedia === 'function') {
      proto.attachMedia = function (media) {
        if (media && typeof media === 'object') {
          const prev = activeHlsByMediaEl.get(media);
          if (prev && prev !== this) {
            try { prev.destroy(); } catch (_) {}
          }
          activeHlsByMediaEl.set(media, this);

          if (!directSrcListenerBound.has(media) && typeof media.addEventListener === 'function') {
            directSrcListenerBound.add(media);
            media.addEventListener('loadstart', () => {
              const cur = activeHlsByMediaEl.get(media);
              if (!cur) return;
              const attrSrc = typeof media.getAttribute === 'function' ? (media.getAttribute('src') || '') : '';
              const propSrc = String(media.src || '');
              const effective = attrSrc || propSrc;
              if (effective && !effective.startsWith('blob:')) {
                activeHlsByMediaEl.delete(media);
                try { cur.destroy(); } catch (_) {}
              }
            });
          }
        }
        return origAttachMedia.apply(this, arguments);
      };
    }

    if (typeof origRecoverMediaError === 'function') {
      proto.recoverMediaError = function () {
        this._jeemMediaRecoverCount = (this._jeemMediaRecoverCount || 0) + 1;
        if (this._jeemMediaRecoverCount <= MAX_HLS_MEDIA_RECOVERIES) {
          return origRecoverMediaError.apply(this, arguments);
        }
        const media = this.media;
        try { this.destroy(); } catch (_) {}
        if (media && typeof media.dispatchEvent === 'function') {
          try { media.dispatchEvent(new Event('error')); } catch (_) {}
        }
        return undefined;
      };
    }

    if (typeof origDestroy === 'function') {
      proto.destroy = function () {
        if (this._jeemDestroyed) return undefined;
        this._jeemDestroyed = true;
        if (this.media && activeHlsByMediaEl.get(this.media) === this) {
          activeHlsByMediaEl.delete(this.media);
        }
        return origDestroy.apply(this, arguments);
      };
    }
  }

  installHlsSafetyGuards(global.Hls);

  class JeemAudioEngine {
    constructor() {
      this.ctx = null;
      this.mediaSource = null;
      this.graphInitialized = false;

      this._elementSources = new WeakMap();
      this._hlsMap = new WeakMap();

      this.stdInput = null;
      this.dryGain = null;
      this.distortionNode = null;
      this.distortionGain = null;
      this.delayNode = null;
      this.delayFeedback = null;
      this.delayGain = null;
      this.convolverNode = null;
      this.reverbGain = null;

      this.hqInput = null;
      this.hqCompressor = null;
      this.hqBass = null;
      this.hqVocal = null;
      this.hqAir = null;
      this.hqSaturation = null;
      this.hqLimiter = null;

      this.eqLow = null;
      this.eqMid = null;
      this.eqHigh = null;
      this.eqPreamp = null;
      this.eqBands = [];

      this.masterGain = null;
      this.analyserNode = null;
      this.normGain = null;
      this.normLimiter = null;
      this.levelAnalyser = null;
      this.levelBuf = null;
      this.fadeGain = null;
      this.bus = null;
      this._analyserConnected = false;
      this._suspendTimer = null;
      this._attachedElement = null;
      this._attachedListeners = null;
      this._tailAttachedEl = null;
      this._tailConnected = false;
      this._routingState = null;
      this._crossfadeEndTime = 0;
      this._outputDeviceId = null;

      this.hqEnabled = false;
      this.hqSettings = {
        engine: 'hqmusic-3',
        preset: 'studio',
        vocal: 0,
        air: 0,
        bass: 0
      };
      this.audioSettings = {
        speed: 1.0,
        speedPitch: 1.0,
        pitch: 0,
        reverb: 0,
        distortion: 0,
        volume: 1.0,
        echo: 0,
        eq: { low: 0, mid: 0, high: 0 },
        eqBands: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
      };
      this.isMuted = false;
      this.volume = 0.85;
      this.appliedElementVolume = 0.85 * 0.85;
    }

    get audioEl() {
      return this._attachedElement;
    }

    _needsResume() {
      return Boolean(this.ctx && (this.ctx.state === 'suspended' || this.ctx.state === 'interrupted'));
    }

    _isAnyElementPlaying() {
      const mainPlaying = Boolean(this._attachedElement && !this._attachedElement.paused);
      const tailPlaying = Boolean(this._tailAttachedEl && !this._tailAttachedEl.paused);
      return mainPlaying || tailPlaying;
    }

    _getOrCreateMediaSource(el) {
      if (!el || !this.ctx) return null;
      let node = this._elementSources.get(el);
      if (!node) {
        node = this.ctx.createMediaElementSource(el);
        this._elementSources.set(el, node);
      }
      return node;
    }

    _syncTailVolumeFromMain() {
      const tail = this._tailAttachedEl;
      if (!tail) return;
      const main = this._attachedElement;
      const targetVol = main && Number.isFinite(main.volume)
        ? clamp(main.volume, 0, 1, 1)
        : clamp(this.appliedElementVolume, 0, 1, 1);
      const targetMuted = main
        ? Boolean(main.muted || this.isMuted)
        : Boolean(this.isMuted);
      try {
        if (tail.volume !== targetVol) tail.volume = targetVol;
        if (tail.muted !== targetMuted) tail.muted = targetMuted;
      } catch (_) {}
    }

    syncVolume(volLinear, muted) {
      if (volLinear !== undefined || muted !== undefined) {
        if (volLinear !== undefined) this.volume = clamp(volLinear, 0, 1, 0.85);
        if (muted !== undefined) this.isMuted = Boolean(muted);
        this._applyMasterVolume();
      } else {
        this._syncTailVolumeFromMain();
      }
    }

    async setOutputDevice(deviceId, fallbackElement) {
      installHlsSafetyGuards(global.Hls);
      const targetId = (!deviceId || deviceId === 'default') ? '' : String(deviceId);
      const output = this.graphInitialized ? this.ctx : this._attachedElement || fallbackElement;
      try {
        if (typeof output?.setSinkId === 'function') await output.setSinkId(targetId);
        else if (targetId) return false;
        // The user may have started playback while the device chooser was open.
        if (this.graphInitialized && output !== this.ctx) {
          if (typeof this.ctx.setSinkId === 'function') await this.ctx.setSinkId(targetId);
          else if (targetId) return false;
        }
      } catch (_) { return false; }
      this._outputDeviceId = targetId;
      return true;
    }

    destroyHls(mediaEl) {
      const target = mediaEl || this._attachedElement;
      if (!target) return;
      const tracked = this._hlsMap.get(target) || activeHlsByMediaEl.get(target);
      if (tracked) {
        this._hlsMap.delete(target);
        activeHlsByMediaEl.delete(target);
        try { tracked.destroy(); } catch (_) {}
      }
    }

    attachHls(mediaEl, url, hlsConfig, callbacks) {
      installHlsSafetyGuards(global.Hls);
      const HlsCtor = global.Hls;
      if (!mediaEl || !url || !HlsCtor || typeof HlsCtor.isSupported !== 'function' || !HlsCtor.isSupported()) {
        return null;
      }
      this.destroyHls(mediaEl);
      const hls = new HlsCtor(Object.assign({
        enableWorker: true,
        lowLatencyMode: true,
        maxBufferLength: 30,
        maxMaxBufferLength: 60,
        maxBufferSize: 30 * 1000 * 1000
      }, hlsConfig || {}));
      this._hlsMap.set(mediaEl, hls);

      let netRetries = 0;
      hls.on(HlsCtor.Events.ERROR, (_, errData) => {
        if (!errData || !errData.fatal) return;
        if (errData.type === HlsCtor.ErrorTypes.NETWORK_ERROR && netRetries < 2) {
          netRetries++;
          try { hls.startLoad(); } catch (_) {}
        } else if (errData.type === HlsCtor.ErrorTypes.MEDIA_ERROR) {
          hls.recoverMediaError();
        } else {
          this.destroyHls(mediaEl);
          if (callbacks && typeof callbacks.onFatal === 'function') {
            callbacks.onFatal(errData);
          } else if (typeof mediaEl.dispatchEvent === 'function') {
            try { mediaEl.dispatchEvent(new Event('error')); } catch (_) {}
          }
        }
      });
      if (callbacks && typeof callbacks.onManifestParsed === 'function') {
        hls.on(HlsCtor.Events.MANIFEST_PARSED, callbacks.onManifestParsed);
      }
      hls.loadSource(url);
      hls.attachMedia(mediaEl);
      return hls;
    }

    _createReverbImpulse(ctx) {
      const rate = clamp(ctx && ctx.sampleRate, 8000, 384000, 44100);
      const len = Math.max(1, Math.floor(rate * 0.6));
      const impulse = ctx.createBuffer(2, len, rate);
      const left = impulse.getChannelData(0);
      const right = impulse.getChannelData(1);
      for (let i = 0; i < len; i++) {
        const decay = Math.exp(-i / (rate * 0.15));
        left[i] = (Math.random() * 2 - 1) * decay;
        right[i] = (Math.random() * 2 - 1) * decay;
      }
      return impulse;
    }

    _makeDistortionCurve(amount = 0) {
      const n = 256;
      const curve = new Float32Array(n);
      const k = clamp(amount, 0, 100, 0) * 2.5;
      for (let i = 0; i < n; i++) {
        const x = (i * 2) / n - 1;
        if (k <= 0) {
          curve[i] = x;
        } else {
          curve[i] = ((3 + k) * x * 20 * (Math.PI / 180)) / (Math.PI + k * Math.abs(x));
        }
      }
      return curve;
    }

    _makeHarmonicCurve(amount = 0) {
      const n = 256;
      const curve = new Float32Array(n);
      const k = clamp(amount, 0, 10, 0) * 0.02;
      for (let i = 0; i < n; i++) {
        const x = (i * 2) / n - 1;
        curve[i] = x - k * Math.pow(x, 3);
      }
      return curve;
    }

    init(audioElement) {
      installHlsSafetyGuards(global.Hls);
      if (!audioElement) return;

      if (this.ctx) {
        if (!audioElement.paused && this._needsResume()) {
          this.resumeAudioContext();
        }
      } else {
        const AC = global.AudioContext || global.webkitAudioContext;
        if (!AC) return;
        this.ctx = new AC({ latencyHint: 'playback' });
        if (typeof this.ctx.addEventListener === 'function') {
          this.ctx.addEventListener('statechange', () => {
            if (this._needsResume() && this._isAnyElementPlaying()) {
              this.resumeAudioContext();
            }
          });
        }
        let savedSink = this._outputDeviceId;
        if (savedSink === null && typeof localStorage !== 'undefined') {
          try {
            const raw = localStorage.getItem('jeem_audio_output_device');
            savedSink = (!raw || raw === 'default') ? '' : raw;
          } catch (_) {
            savedSink = '';
          }
        }
        if (savedSink) {
          this._outputDeviceId = savedSink;
          const failed = () => {
            if (this._outputDeviceId !== savedSink) return;
            this._outputDeviceId = '';
            global.dispatchEvent?.(new CustomEvent('jeem:output-unavailable', { detail: savedSink }));
          };
          try { Promise.resolve(this.ctx.setSinkId(savedSink)).catch(failed); }
          catch (_) { failed(); }
        }
        if (!audioElement.paused && this._needsResume()) {
          this.resumeAudioContext();
        }
      }

      if (this._attachedElement !== audioElement) {
        if (this._attachedElement && this._attachedListeners) {
          const prev = this._attachedElement;
          const l = this._attachedListeners;
          prev.removeEventListener('play', l.onPlay);
          prev.removeEventListener('pause', l.onPause);
          prev.removeEventListener('ended', l.onEnded);
          prev.removeEventListener('volumechange', l.onVolume);
        }
        const listeners = {
          onPlay: () => this.resumeAudioContext(),
          onPause: () => this.suspendAudioContextDebounced(5000),
          onEnded: () => this.suspendAudioContextDebounced(5000),
          onVolume: () => this._syncTailVolumeFromMain()
        };
        this._attachedElement = audioElement;
        this._attachedListeners = listeners;
        audioElement.addEventListener('play', listeners.onPlay);
        audioElement.addEventListener('pause', listeners.onPause);
        audioElement.addEventListener('ended', listeners.onEnded);
        audioElement.addEventListener('volumechange', listeners.onVolume);
      }

      if (!this.graphInitialized) {
        try {
          const nyquist = Math.max(2000, (this.ctx.sampleRate || 44100) * 0.48);
          const safeFreq = f => clamp(f, 10, nyquist, 1000);

          this.mediaSource = this._getOrCreateMediaSource(audioElement);
          this.sourceMix = this.ctx.createGain();
          this.mediaSource.connect(this.sourceMix);

          this.stdInput = this.ctx.createGain();
          this.hqInput = this.ctx.createGain();

          this.hqCompressor = this.ctx.createDynamicsCompressor();

          this.hqBass = this.ctx.createBiquadFilter();
          this.hqBass.type = 'lowshelf';
          this.hqBass.frequency.value = safeFreq(80);

          this.hqVocal = this.ctx.createBiquadFilter();
          this.hqVocal.type = 'peaking';
          this.hqVocal.frequency.value = safeFreq(2500);
          this.hqVocal.Q.value = 1.2;

          this.hqAir = this.ctx.createBiquadFilter();
          this.hqAir.type = 'highshelf';
          this.hqAir.frequency.value = safeFreq(9000);

          this.hqSaturation = this.ctx.createWaveShaper();
          this.hqSaturation.oversample = '2x';

          this.hqLimiter = this.ctx.createDynamicsCompressor();
          this.hqLimiter.threshold.value = -1;
          this.hqLimiter.knee.value = 0;
          this.hqLimiter.ratio.value = 20;
          this.hqLimiter.attack.value = 0.005;
          this.hqLimiter.release.value = 0.05;

          this.hqInput.connect(this.hqCompressor);
          this.hqCompressor.connect(this.hqBass);
          this.hqBass.connect(this.hqVocal);
          this.hqVocal.connect(this.hqAir);
          this.hqAir.connect(this.hqSaturation);
          this.hqSaturation.connect(this.hqLimiter);

          this.dryGain = this.ctx.createGain();
          this.dryGain.gain.value = 1.0;

          this.distortionNode = this.ctx.createWaveShaper();
          this.distortionNode.oversample = 'none';
          this.distortionNode.curve = this._makeDistortionCurve(0);
          this.distortionGain = this.ctx.createGain();
          this.distortionGain.gain.value = 0.0;

          this.delayNode = this.ctx.createDelay(1.0);
          this.delayNode.delayTime.value = 0.3;
          this.delayFeedback = this.ctx.createGain();
          this.delayFeedback.gain.value = 0.35;
          this.delayGain = this.ctx.createGain();
          this.delayGain.gain.value = 0.0;
          this.delayNode.connect(this.delayFeedback);
          this.delayFeedback.connect(this.delayNode);
          this.delayNode.connect(this.delayGain);

          this.convolverNode = this.ctx.createConvolver();
          this.convolverNode.buffer = this._createReverbImpulse(this.ctx);
          this.reverbGain = this.ctx.createGain();
          this.reverbGain.gain.value = 0.0;

          this.masterGain = this.ctx.createGain();
          this.analyserNode = this.ctx.createAnalyser();
          this.analyserNode.fftSize = 128;
          this.analyserNode.smoothingTimeConstant = 0.8;

          this.normGain = this.ctx.createGain();
          this.normLimiter = this.ctx.createDynamicsCompressor();
          this.normLimiter.threshold.value = -2;
          this.normLimiter.knee.value = 0;
          this.normLimiter.ratio.value = 20;
          this.normLimiter.attack.value = 0.003;
          this.normLimiter.release.value = 0.1;
          this.levelAnalyser = this.ctx.createAnalyser();
          this.levelAnalyser.fftSize = 2048;
          this.levelBuf = new Float32Array(this.levelAnalyser.fftSize);

          this.eqLow = this.ctx.createBiquadFilter();
          this.eqLow.type = 'lowshelf';
          this.eqLow.frequency.value = safeFreq(200);
          this.eqMid = this.ctx.createBiquadFilter();
          this.eqMid.type = 'peaking';
          this.eqMid.frequency.value = safeFreq(1000);
          this.eqMid.Q.value = 0.9;
          this.eqHigh = this.ctx.createBiquadFilter();
          this.eqHigh.type = 'highshelf';
          this.eqHigh.frequency.value = safeFreq(4000);
          this.eqLow.connect(this.eqMid);
          this.eqMid.connect(this.eqHigh);

          const EQ_BAND_FREQS = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
          this.eqBands = EQ_BAND_FREQS.map(f => {
            const node = this.ctx.createBiquadFilter();
            node.type = 'peaking';
            node.frequency.value = safeFreq(f);
            node.Q.value = 1.41; // one octave per band
            node.gain.value = 0;
            return node;
          });
          // Pre-amp: boosted bands are compensated so the signal does not clip.
          this.eqPreamp = this.ctx.createGain();
          this.eqHigh.connect(this.eqPreamp);
          this.eqPreamp.connect(this.eqBands[0]);
          this._applyEqPreamp();
          for (let i = 0; i < this.eqBands.length - 1; i++) {
            this.eqBands[i].connect(this.eqBands[i + 1]);
          }

          this.bus = this.ctx.createGain();
          this.fadeGain = this.ctx.createGain();
          this.fadeGain.gain.value = 1.0;
          this.masterGain.connect(this.normGain);
          this.normGain.connect(this.normLimiter);
          this.normLimiter.connect(this.analyserNode);
          this.analyserNode.connect(this.fadeGain);
          this.fadeGain.connect(this.ctx.destination);

          this.graphInitialized = true;
          this._updateRouting();
        } catch (e) {
          console.warn('[AudioEngine] Graph initialization notice:', e);
        }
      } else if (this.mediaSource && this._attachedElement) {
        const currentSrc = this._getOrCreateMediaSource(this._attachedElement);
        if (currentSrc && currentSrc !== this.mediaSource) {
          try { this.mediaSource.disconnect(); } catch (_) {}
          this.mediaSource = currentSrc;
          this.mediaSource.connect(this.sourceMix);
        }
      }

      this.applySettings();
      if (audioElement.paused && !this._isAnyElementPlaying()) {
        this.suspendAudioContextDebounced(5000);
      }
    }

    _isEqActive() {
      const s = this.audioSettings;
      if (s.eq && (finite(s.eq.low) !== 0 || finite(s.eq.mid) !== 0 || finite(s.eq.high) !== 0)) return true;
      if (Array.isArray(s.eqBands) && s.eqBands.some(v => finite(v) !== 0)) return true;
      return false;
    }

    _updateRouting() {
      if (!this.graphInitialized || !this.mediaSource) return;

      const s = this.audioSettings;
      const isEqOn = this._isEqActive();
      const isReverbOn = finite(s.reverb) > 0;
      const isEchoOn = finite(s.echo) > 0;
      const isDistortionOn = finite(s.distortion) > 0;
      const isHqOn = !!this.hqEnabled;

      const stateKey = `${isHqOn}_${isEqOn}_${isReverbOn}_${isEchoOn}_${isDistortionOn}`;
      if (this._routingState === stateKey) return;
      this._routingState = stateKey;

      try {
        this.sourceMix.disconnect();
        this.stdInput.disconnect();
        this.hqLimiter.disconnect();
        this.bus.disconnect();
        this.dryGain.disconnect();
        if (this.eqBands && this.eqBands.length) {
          this.eqBands[this.eqBands.length - 1].disconnect();
        }
        this.distortionNode.disconnect();
        this.distortionGain.disconnect();
        this.delayGain.disconnect();
        this.convolverNode.disconnect();
        this.reverbGain.disconnect();
      } catch (_) {}

      const inputNode = isHqOn ? this.hqLimiter : this.stdInput;
      if (isHqOn) {
        this.sourceMix.connect(this.hqInput);
      } else {
        this.sourceMix.connect(this.stdInput);
      }

      if (isEqOn) {
        inputNode.connect(this.eqLow);
        this.eqBands[this.eqBands.length - 1].connect(this.bus);
      } else {
        inputNode.connect(this.bus);
      }

      this.bus.connect(this.dryGain);
      if (this.levelAnalyser) this.bus.connect(this.levelAnalyser);
      this.dryGain.connect(this.masterGain);

      if (isDistortionOn) {
        this.bus.connect(this.distortionNode);
        this.distortionNode.connect(this.distortionGain);
        this.distortionGain.connect(this.masterGain);
      }

      if (isEchoOn) {
        this.bus.connect(this.delayNode);
        this.delayGain.connect(this.masterGain);
      }

      if (isReverbOn) {
        this.bus.connect(this.convolverNode);
        this.convolverNode.connect(this.reverbGain);
        this.reverbGain.connect(this.masterGain);
      }

      this._applyHqParams();
    }

    attachTailElement(audioEl) {
      if (!audioEl || !this.ctx || !this.graphInitialized || !this.sourceMix) return false;
      try {
        if (this._tailAttachedEl === audioEl && this.tailGain && this.tailSource) {
          if (!this._tailConnected) {
            this.tailSource.connect(this.tailGain);
            this.tailGain.connect(this.sourceMix);
            this._tailConnected = true;
          }
          this._syncTailVolumeFromMain();
          return true;
        }

        this.cleanupCrossfadeTail();

        this.tailSource = this._getOrCreateMediaSource(audioEl);
        this.tailGain = this.ctx.createGain();
        this.tailGain.gain.value = 0;
        this.tailSource.connect(this.tailGain);
        this.tailGain.connect(this.sourceMix);
        this._tailAttachedEl = audioEl;
        this._tailConnected = true;
        this._syncTailVolumeFromMain();
        return true;
      } catch (_) {
        return false;
      }
    }

    startCrossfade(cfTailAudio, durationSec = 4.0) {
      if (cfTailAudio) {
        this.attachTailElement(cfTailAudio);
        this._syncTailVolumeFromMain();
      }
      this.crossfadeIn(durationSec);
    }

    cleanupCrossfadeTail() {
      if (this._tailAttachedEl) {
        this.destroyHls(this._tailAttachedEl);
      }
      if (this.tailGain) {
        try { this.tailGain.disconnect(); } catch (_) {}
      }
      if (this.tailSource) {
        try { this.tailSource.disconnect(); } catch (_) {}
      }
      this._tailConnected = false;
    }

    detachTailElement() {
      this.cleanupCrossfadeTail();
      this._tailAttachedEl = null;
      this.tailSource = null;
      this.tailGain = null;
    }

    setTailGain(val) {
      if (!this.tailGain || !this.ctx) return;
      const clamped = clamp(val, 0, 1, 0);
      if (clamped > 0) {
        if (!this._tailConnected && this.tailSource && this.sourceMix) {
          try {
            this.tailSource.connect(this.tailGain);
            this.tailGain.connect(this.sourceMix);
            this._tailConnected = true;
          } catch (_) {}
        }
        this._syncTailVolumeFromMain();
      }
      try {
        this.tailGain.gain.cancelScheduledValues(this.ctx.currentTime);
        this.tailGain.gain.setValueAtTime(clamped, this.ctx.currentTime);
      } catch (_) {}
      this.tailGain.gain.value = clamped;
      if (clamped <= 0 && this._tailConnected) {
        try { this.tailGain.disconnect(); } catch (_) {}
        try { if (this.tailSource) this.tailSource.disconnect(); } catch (_) {}
        this._tailConnected = false;
      }
    }

    flushEffects() {
      if (!this.graphInitialized || !this.ctx) return;
      try {
        if (this.delayNode) {
          const dt = clamp(this.delayNode.delayTime.value, 0.01, 1.0, 0.3);
          const fb = this.delayFeedback ? clamp(this.delayFeedback.gain.value, 0, 0.95, 0.35) : 0.35;
          try {
            this.delayNode.disconnect();
            if (this.delayFeedback) this.delayFeedback.disconnect();
          } catch (_) {}
          this.delayNode = this.ctx.createDelay(1.0);
          this.delayNode.delayTime.value = dt;
          this.delayFeedback = this.ctx.createGain();
          this.delayFeedback.gain.value = fb;
          this.delayNode.connect(this.delayFeedback);
          this.delayFeedback.connect(this.delayNode);
          if (this.delayGain) this.delayNode.connect(this.delayGain);
        }
        if (this.convolverNode) {
          try {
            this.convolverNode.disconnect();
          } catch (_) {}
          this.convolverNode = this.ctx.createConvolver();
          this.convolverNode.buffer = this._createReverbImpulse(this.ctx);
          if (this.reverbGain) this.convolverNode.connect(this.reverbGain);
        }
        this._routingState = null;
        this._updateRouting();
      } catch (_) {}
    }

    setHqEnabled(enabled) {
      if (this.hqEnabled === Boolean(enabled)) return;
      this.hqEnabled = Boolean(enabled);
      if (this.graphInitialized) this._updateRouting();
    }

    setHqSettings(settings) {
      if (settings && typeof settings === 'object') {
        Object.assign(this.hqSettings, settings);
      }
      if (this.graphInitialized) this._applyHqParams();
    }

    _applyHqParams() {
      if (!this.hqCompressor) return;

      if (!this.hqEnabled) {
        const ctx = this.ctx;
        if (ctx) {
          if (this.hqBass) this.hqBass.gain.setTargetAtTime(0, ctx.currentTime, 0.02);
          if (this.hqVocal) this.hqVocal.gain.setTargetAtTime(0, ctx.currentTime, 0.02);
          if (this.hqAir) this.hqAir.gain.setTargetAtTime(0, ctx.currentTime, 0.02);
        }
        return;
      }

      const nyquist = Math.max(2000, ((this.ctx && this.ctx.sampleRate) || 44100) * 0.48);
      let baseBass = 0, baseVocal = 0, baseAir = 0;
      let satAmount = 0;

      this.hqCompressor.threshold.value = -12;
      this.hqCompressor.knee.value = 10;
      this.hqCompressor.ratio.value = 1.5;
      this.hqCompressor.attack.value = 0.01;
      this.hqCompressor.release.value = 0.1;

      switch (this.hqSettings.engine) {
        case 'hqmusic-3':
          satAmount = 0.5;
          break;
        case 'glyphs-7B':
          satAmount = 0.2;
          baseAir = 2.5;
          this.hqAir.frequency.value = clamp(9000, 100, nyquist, 9000);
          break;
        case 'fyro1.1':
          satAmount = 0.2;
          baseBass = 3.0;
          this.hqBass.frequency.value = clamp(80, 20, nyquist, 80);
          this.hqCompressor.ratio.value = 2.0;
          break;
      }

      if (this._saturationAmount !== satAmount) {
        this.hqSaturation.curve = this._makeHarmonicCurve(satAmount);
        this._saturationAmount = satAmount;
      }

      this.hqBass.gain.value = clamp(baseBass + finite(this.hqSettings.bass) * 0.08, -4, 4, 0);
      this.hqVocal.gain.value = clamp(baseVocal + finite(this.hqSettings.vocal) * 0.08, -4, 4, 0);
      this.hqAir.gain.value = clamp(baseAir + finite(this.hqSettings.air) * 0.08, -4, 4, 0);
    }

    setAudioSettings(settings, audioElement) {
      if (settings && typeof settings === 'object') {
        Object.assign(this.audioSettings, settings);
      }
      this.applySettings(audioElement);
    }

    _computeEqPreampLinear(settings) {
      const s = settings || this.audioSettings;
      const bands = Array.isArray(s.eqBands) ? s.eqBands.map(v => clamp(v, -12, 12, 0)) : [];
      let peakTenBand = 0;
      for (let i = 0; i < bands.length; i++) {
        const cur = Math.max(0, bands[i]);
        const left = i > 0 ? Math.max(0, bands[i - 1]) * 0.28 : 0;
        const right = i + 1 < bands.length ? Math.max(0, bands[i + 1]) * 0.28 : 0;
        peakTenBand = Math.max(peakTenBand, cur + left + right);
      }
      const eq3 = s.eq || {};
      const peakThreeBand = Math.max(
        0,
        clamp(eq3.low, -12, 12, 0),
        clamp(eq3.mid, -12, 12, 0),
        clamp(eq3.high, -12, 12, 0)
      );
      const totalBoostDb = Math.min(24, peakTenBand * 0.8 + peakThreeBand * 0.8);
      return Math.pow(10, -totalBoostDb / 20);
    }

    setEq(eq, refresh = true) {
      if (!eq || typeof eq !== 'object') return;
      if (!this.audioSettings.eq) this.audioSettings.eq = { low: 0, mid: 0, high: 0 };
      if (eq.low !== undefined) this.audioSettings.eq.low = clamp(eq.low, -12, 12, 0);
      if (eq.mid !== undefined) this.audioSettings.eq.mid = clamp(eq.mid, -12, 12, 0);
      if (eq.high !== undefined) this.audioSettings.eq.high = clamp(eq.high, -12, 12, 0);
      if (this.eqLow) this.eqLow.gain.value = this.audioSettings.eq.low;
      if (this.eqMid) this.eqMid.gain.value = this.audioSettings.eq.mid;
      if (this.eqHigh) this.eqHigh.gain.value = this.audioSettings.eq.high;
      if (refresh) {
        this._applyEqPreamp();
        if (this.graphInitialized) this._updateRouting();
      }
    }

    _applyEqPreamp() {
      if (!this.eqPreamp || !this.ctx) return;
      const gain = clamp(this._computeEqPreampLinear(this.audioSettings), 0.05, 1.0, 1.0);
      this.eqPreamp.gain.setTargetAtTime(gain, this.ctx.currentTime, 0.03);
    }

    setEqBands(gains, refresh = true) {
      if (!Array.isArray(gains)) return;
      if (!Array.isArray(this.audioSettings.eqBands)) {
        this.audioSettings.eqBands = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
      }
      for (let i = 0; i < 10; i++) {
        const val = clamp(gains[i], -12, 12, 0);
        this.audioSettings.eqBands[i] = val;
        if (this.eqBands && this.eqBands[i]) {
          if (this.ctx && this.eqBands[i].gain.setTargetAtTime) {
            this.eqBands[i].gain.setTargetAtTime(val, this.ctx.currentTime, 0.02);
          } else {
            this.eqBands[i].gain.value = val;
          }
        }
      }
      if (refresh) {
        this._applyEqPreamp();
        if (this.graphInitialized) this._updateRouting();
      }
    }

    setVolume(volume, isMuted) {
      this.volume = clamp(volume, 0, 1, 0.85);
      this.isMuted = Boolean(isMuted);
      this._applyMasterVolume();
    }

    applySettings(audioElement) {
      const s = this.audioSettings;
      const speed = clamp(s.speed, 0.25, 4.0, 1.0);
      const speedPitch = clamp(s.speedPitch, 0.25, 4.0, 1.0);
      const pitch = clamp(s.pitch, -24, 24, 0);
      const reverb = clamp(s.reverb, 0, 100, 0);
      const echo = clamp(s.echo, 0, 100, 0);
      const distortion = clamp(s.distortion, 0, 100, 0);

      if (audioElement) {
        if (speedPitch !== 1.0 || pitch !== 0) {
          audioElement.preservesPitch = false;
          audioElement.webkitPreservesPitch = false;
          audioElement.mozPreservesPitch = false;
          const pitchMultiplier = Math.pow(2, pitch / 12);
          audioElement.playbackRate = clamp(speedPitch * pitchMultiplier, 0.1, 8.0, 1.0);
        } else {
          audioElement.preservesPitch = true;
          audioElement.webkitPreservesPitch = true;
          audioElement.mozPreservesPitch = true;
          audioElement.playbackRate = speed;
        }
      }

      if (s.eq) this.setEq(s.eq, false);
      if (s.eqBands) this.setEqBands(s.eqBands, false);
      this._applyEqPreamp();

      if (this.reverbGain) this.reverbGain.gain.value = reverb / 100;
      if (this.delayGain) this.delayGain.gain.value = echo / 100;

      if (this.distortionNode && this.distortionGain) {
        if (distortion > 0) {
          if (this._curveStrength !== distortion) {
            this.distortionNode.curve = this._makeDistortionCurve(distortion);
            this._curveStrength = distortion;
          }
          this.distortionGain.gain.value = (distortion / 100) * 0.75;
          if (this.dryGain) this.dryGain.gain.value = 1.0 - (distortion / 100) * 0.4;
        } else {
          this.distortionGain.gain.value = 0.0;
          if (this.dryGain) this.dryGain.gain.value = 1.0;
        }
      }

      if (this.graphInitialized) this._updateRouting();
      this._applyMasterVolume();
    }

    _applyMasterVolume() {
      if (this.fadeGain && this.ctx) {
        try {
          if (this.fadeGain.gain.value <= 0.01) {
            this.fadeGain.gain.cancelScheduledValues(this.ctx.currentTime);
            this.fadeGain.gain.setValueAtTime(1.0, this.ctx.currentTime);
          }
        } catch (_) {}
      }
      const raw = this.isMuted ? 0 : clamp(this.volume, 0, 1, 0.85);
      const vol = raw * raw;
      this.appliedElementVolume = vol;
      if (this._attachedElement) {
        try {
          this._attachedElement.volume = vol;
          this._attachedElement.muted = this.graphInitialized ? false : Boolean(this.isMuted);
        } catch (_) {}
      }
      this._syncTailVolumeFromMain();

      if (this.masterGain) {
        const gainSetting = clamp(this.audioSettings.volume, 0, 4.0, 1.0);
        const target = this.isMuted ? 0 : gainSetting;
        if (this.ctx) {
          const now = this.ctx.currentTime;
          const inActiveCrossfade = !this.isMuted && now < (this._crossfadeEndTime || 0);
          if (!inActiveCrossfade) {
            try {
              if (this.isMuted) this._crossfadeEndTime = 0;
              this.masterGain.gain.cancelScheduledValues(now);
              this.masterGain.gain.setValueAtTime(target, now);
            } catch (_) {}
            this.masterGain.gain.value = target;
          }
        } else {
          this.masterGain.gain.value = target;
        }
      }
    }

    isModified() {
      const s = this.audioSettings;
      const eqMod = s.eq ? (finite(s.eq.low) !== 0 || finite(s.eq.mid) !== 0 || finite(s.eq.high) !== 0) : false;
      const eqBandsMod = Array.isArray(s.eqBands) ? s.eqBands.some(v => finite(v) !== 0) : false;
      return finite(s.speed, 1) !== 1.0 || finite(s.speedPitch, 1) !== 1.0 || finite(s.pitch, 0) !== 0 ||
        finite(s.reverb, 0) !== 0 || finite(s.distortion, 0) !== 0 || finite(s.volume, 1) !== 1.0 ||
        finite(s.echo, 0) !== 0 || eqMod || eqBandsMod;
    }

    fadeOut(durationSec = 0.25) {
      if (this.masterGain && this.ctx) {
        const dur = clamp(durationSec, 0.02, 10, 0.25);
        this._crossfadeEndTime = 0;
        const current = clamp(this.masterGain.gain.value, 0.001, 4.0, 1.0);
        const now = this.ctx.currentTime;
        this.masterGain.gain.cancelScheduledValues(now);
        this.masterGain.gain.setValueAtTime(current, now);
        this.masterGain.gain.exponentialRampToValueAtTime(0.001, now + dur);
      }
    }

    fadeIn(durationSec = 0.35) {
      if (this.masterGain && this.ctx) {
        const dur = clamp(durationSec, 0.02, 10, 0.35);
        this._crossfadeEndTime = 0;
        const now = this.ctx.currentTime;
        this.masterGain.gain.cancelScheduledValues(now);
        const targetVol = (this.isMuted ? 0 : 1) * clamp(this.audioSettings.volume, 0, 4.0, 1.0);
        if (targetVol <= 0.001) {
          this.masterGain.gain.setValueAtTime(0, now);
          return;
        }
        this.masterGain.gain.setValueAtTime(0.001, now);
        this.masterGain.gain.exponentialRampToValueAtTime(targetVol, now + dur);
      }
    }

    crossfadeIn(durationSec = 4.0) {
      if (!this.masterGain || !this.ctx) return;
      const dur = clamp(durationSec, 0.2, 15.0, 4.0);
      const targetVol = (this.isMuted ? 0 : 1) * clamp(this.audioSettings.volume, 0, 4.0, 1.0);
      const now = this.ctx.currentTime;
      this.masterGain.gain.cancelScheduledValues(now);
      if (targetVol <= 0.001) {
        this._crossfadeEndTime = 0;
        this.masterGain.gain.setValueAtTime(0, now);
        return;
      }
      this._crossfadeEndTime = now + dur;
      try {
        const steps = 64;
        const curve = new Float32Array(steps);
        for (let i = 0; i < steps; i++) {
          const p = i / (steps - 1);
          curve[i] = Math.max(0.0001, Math.sin(p * Math.PI * 0.5) * targetVol);
        }
        this.masterGain.gain.setValueAtTime(curve[0], now);
        this.masterGain.gain.setValueCurveAtTime(curve, now, dur);
      } catch (_) {
        this.masterGain.gain.setValueAtTime(0.001, now);
        this.masterGain.gain.linearRampToValueAtTime(targetVol, now + dur);
      }
    }

    getAnalyserNode() {
      return this.analyserNode;
    }

    setAnalyserEnabled(enabled) {
      this._analyserConnected = Boolean(enabled);
    }

    suspendAudioContextDebounced(delayMs = 5000) {
      if (this._suspendTimer) clearTimeout(this._suspendTimer);
      this._suspendTimer = setTimeout(() => {
        this._suspendTimer = null;
        if (this._isAnyElementPlaying()) return;
        if (this.ctx && this.ctx.state === 'running') {
          try {
            const p = this.ctx.suspend();
            if (p && typeof p.catch === 'function') p.catch(() => {});
          } catch (_) {}
        }
      }, clamp(delayMs, 200, 60000, 5000));
    }

    resumeAudioContext() {
      if (this._suspendTimer) {
        clearTimeout(this._suspendTimer);
        this._suspendTimer = null;
      }
      if (this._needsResume()) {
        try {
          const p = this.ctx.resume();
          return (p && typeof p.catch === 'function') ? p.catch(() => {}) : Promise.resolve();
        } catch (_) {
          return Promise.resolve();
        }
      }
      return undefined;
    }

    setHidden(hidden) {
      if (this.analyserNode) {
        this.analyserNode.fftSize = hidden ? 32 : 128;
      }
      if (hidden) this.setAnalyserEnabled(false);
    }

    getFrequencyData(buffer) {
      if (!this._analyserConnected) this.setAnalyserEnabled(true);
      if (this.analyserNode) this.analyserNode.getByteFrequencyData(buffer);
    }

    getTimeDomainData(buffer) {
      if (!this._analyserConnected) this.setAnalyserEnabled(true);
      if (this.analyserNode) this.analyserNode.getByteTimeDomainData(buffer);
    }

    getLevelDb() {
      if (!this.levelAnalyser || !this.levelBuf) return -120;
      if (this.isMuted) return -120;
      const elemVol = clamp(this.appliedElementVolume, 0, 1, 1);
      if (elemVol <= 0.0005) return -120;
      this.levelAnalyser.getFloatTimeDomainData(this.levelBuf);
      let sum = 0;
      for (let i = 0; i < this.levelBuf.length; i++) sum += this.levelBuf[i] * this.levelBuf[i];
      const rms = Math.sqrt(sum / this.levelBuf.length);
      if (!(rms > 0)) return -120;
      const compensated = rms / elemVol;
      return 20 * Math.log10(compensated);
    }

    setNormalizeGainDb(db) {
      if (!this.normGain || !this.ctx) return;
      const safeDb = clamp(db, -24, 24, 0);
      this.normGain.gain.setTargetAtTime(Math.pow(10, safeDb / 20), this.ctx.currentTime, 0.8);
    }

    isLiveStream(audioElement) {
      if (!audioElement) return false;
      const dur = audioElement.duration;
      return !Number.isFinite(dur);
    }

    async renderOffline(sourceBuffer, settingsOverride, hqOverride) {
      const s = settingsOverride || { ...this.audioSettings };
      const hq = hqOverride || { ...this.hqSettings };
      const useHq = Boolean(this.hqEnabled);

      const speed = clamp(s.speed, 0.1, 4.0, 1.0);
      const speedPitch = clamp(s.speedPitch, 0.1, 4.0, 1.0);
      const pitch = clamp(s.pitch, -24, 24, 0);
      const speedFactor = (speedPitch !== 1.0 || pitch !== 0)
        ? clamp(speedPitch * Math.pow(2, pitch / 12), 0.1, 8.0, 1.0)
        : speed;
      const outputLength = Math.max(1, Math.ceil(sourceBuffer.length / Math.max(0.1, speedFactor)));
      const sampleRate = clamp(sourceBuffer.sampleRate, 8000, 384000, 44100);
      const nyquist = Math.max(2000, sampleRate * 0.48);
      const safeFreq = f => clamp(f, 10, nyquist, 1000);

      const offline = new OfflineAudioContext(
        sourceBuffer.numberOfChannels,
        outputLength,
        sampleRate
      );

      const src = offline.createBufferSource();
      src.buffer = sourceBuffer;
      src.playbackRate.value = speedFactor;

      const eqL = offline.createBiquadFilter();
      eqL.type = 'lowshelf';
      eqL.frequency.value = safeFreq(200);
      eqL.gain.value = clamp(s.eq && s.eq.low, -12, 12, 0);

      const eqM = offline.createBiquadFilter();
      eqM.type = 'peaking';
      eqM.frequency.value = safeFreq(1000);
      eqM.Q.value = 0.9;
      eqM.gain.value = clamp(s.eq && s.eq.mid, -12, 12, 0);

      const eqH = offline.createBiquadFilter();
      eqH.type = 'highshelf';
      eqH.frequency.value = safeFreq(4000);
      eqH.gain.value = clamp(s.eq && s.eq.high, -12, 12, 0);

      const eqPre = offline.createGain();
      eqPre.gain.value = clamp(this._computeEqPreampLinear(s), 0.05, 1.0, 1.0);

      eqL.connect(eqM);
      eqM.connect(eqH);
      eqH.connect(eqPre);

      let offlineEqTail = eqPre;
      if (Array.isArray(s.eqBands)) {
        const freqs = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
        const bands = freqs.map((f, i) => {
          const filter = offline.createBiquadFilter();
          filter.type = 'peaking';
          filter.frequency.value = safeFreq(f);
          filter.Q.value = 1.41;
          filter.gain.value = clamp(s.eqBands[i], -12, 12, 0);
          return filter;
        });
        offlineEqTail.connect(bands[0]);
        for (let i = 0; i < bands.length - 1; i++) {
          bands[i].connect(bands[i + 1]);
        }
        offlineEqTail = bands[bands.length - 1];
      }

      let headOut = src;
      if (useHq) {
        const comp = offline.createDynamicsCompressor();
        comp.threshold.value = -12;
        comp.knee.value = 10;
        comp.ratio.value = hq.engine === 'fyro1.1' ? 2.0 : 1.5;
        comp.attack.value = 0.01;
        comp.release.value = 0.1;

        const bass = offline.createBiquadFilter();
        bass.type = 'lowshelf';
        bass.frequency.value = safeFreq(80);
        const baseBass = hq.engine === 'fyro1.1' ? 3.0 : 0;
        bass.gain.value = clamp(baseBass + finite(hq.bass) * 0.08, -4, 4, 0);

        const vocal = offline.createBiquadFilter();
        vocal.type = 'peaking';
        vocal.frequency.value = safeFreq(2500);
        vocal.Q.value = 1.2;
        vocal.gain.value = clamp(finite(hq.vocal) * 0.08, -4, 4, 0);

        const air = offline.createBiquadFilter();
        air.type = 'highshelf';
        air.frequency.value = safeFreq(9000);
        const baseAir = hq.engine === 'glyphs-7B' ? 2.5 : 0;
        air.gain.value = clamp(baseAir + finite(hq.air) * 0.08, -4, 4, 0);

        const sat = offline.createWaveShaper();
        sat.oversample = '4x';
        const satAmount = hq.engine === 'hqmusic-3' ? 0.5 : 0.2;
        sat.curve = this._makeHarmonicCurve(satAmount);

        const hqLim = offline.createDynamicsCompressor();
        hqLim.threshold.value = -1;
        hqLim.knee.value = 0;
        hqLim.ratio.value = 20;
        hqLim.attack.value = 0.005;
        hqLim.release.value = 0.05;

        src.connect(comp);
        comp.connect(bass);
        bass.connect(vocal);
        vocal.connect(air);
        air.connect(sat);
        sat.connect(hqLim);
        headOut = hqLim;
      }

      headOut.connect(eqL);

      const reverbAmt = clamp(s.reverb, 0, 100, 0);
      const echoAmt = clamp(s.echo, 0, 100, 0);
      const distAmt = clamp(s.distortion, 0, 100, 0);

      const dry = offline.createGain();
      const master = offline.createGain();
      master.gain.value = clamp(s.volume, 0, 4.0, 1.0);

      const outLimiter = offline.createDynamicsCompressor();
      outLimiter.threshold.value = -1;
      outLimiter.knee.value = 0;
      outLimiter.ratio.value = 20;
      outLimiter.attack.value = 0.003;
      outLimiter.release.value = 0.08;

      dry.gain.value = distAmt > 0 ? (1.0 - (distAmt / 100) * 0.4) : 1.0;
      offlineEqTail.connect(dry);
      dry.connect(master);

      if (distAmt > 0) {
        const distNode = offline.createWaveShaper();
        distNode.oversample = 'none';
        distNode.curve = this._makeDistortionCurve(distAmt);
        const distGain = offline.createGain();
        distGain.gain.value = (distAmt / 100) * 0.75;
        offlineEqTail.connect(distNode);
        distNode.connect(distGain);
        distGain.connect(master);
      }

      if (echoAmt > 0) {
        const delay = offline.createDelay(1.0);
        delay.delayTime.value = 0.3;
        const feedback = offline.createGain();
        feedback.gain.value = 0.35;
        const echoGain = offline.createGain();
        echoGain.gain.value = echoAmt / 100;
        delay.connect(feedback);
        feedback.connect(delay);
        offlineEqTail.connect(delay);
        delay.connect(echoGain);
        echoGain.connect(master);
      }

      if (reverbAmt > 0) {
        const conv = offline.createConvolver();
        conv.buffer = this._createReverbImpulse(offline);
        const revGain = offline.createGain();
        revGain.gain.value = reverbAmt / 100;
        offlineEqTail.connect(conv);
        conv.connect(revGain);
        revGain.connect(master);
      }

      master.connect(outLimiter);
      outLimiter.connect(offline.destination);

      src.start(0);
      return offline.startRendering();
    }

    audioBufferToWav(buffer) {
      const numChannels = buffer.numberOfChannels;
      const sampleRate = buffer.sampleRate;
      const bitDepth = 16;

      const channels = [];
      for (let i = 0; i < numChannels; i++) {
        channels.push(buffer.getChannelData(i));
      }

      const length = channels[0].length;
      const bytesPerSample = bitDepth / 8;
      const blockAlign = numChannels * bytesPerSample;
      const dataSize = length * blockAlign;
      const headerSize = 44;
      const totalSize = headerSize + dataSize;

      const arrayBuffer = new ArrayBuffer(totalSize);
      const view = new DataView(arrayBuffer);

      const writeString = (offset, str) => {
        for (let i = 0; i < str.length; i++) {
          view.setUint8(offset + i, str.charCodeAt(i));
        }
      };

      writeString(0, 'RIFF');
      view.setUint32(4, totalSize - 8, true);
      writeString(8, 'WAVE');

      writeString(12, 'fmt ');
      view.setUint32(16, 16, true);
      view.setUint16(20, 1, true);
      view.setUint16(22, numChannels, true);
      view.setUint32(24, sampleRate, true);
      view.setUint32(28, sampleRate * blockAlign, true);
      view.setUint16(32, blockAlign, true);
      view.setUint16(34, bitDepth, true);

      writeString(36, 'data');
      view.setUint32(40, dataSize, true);

      let offset = 44;
      for (let i = 0; i < length; i++) {
        for (let ch = 0; ch < numChannels; ch++) {
          const rawSample = channels[ch][i];
          const sample = Number.isFinite(rawSample) ? Math.max(-1, Math.min(1, rawSample)) : 0;
          view.setInt16(offset, sample < 0 ? sample * 0x8000 : sample * 0x7FFF, true);
          offset += 2;
        }
      }

      return new Blob([arrayBuffer], { type: 'audio/wav' });
    }
  }

  global.JeemAudioEngine = JeemAudioEngine;

})(typeof window !== 'undefined' ? window : globalThis);
