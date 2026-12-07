import { isTauriRuntime } from "../api/bridge";

/**
 * Rewrite loopback local backend URLs (`http://127.0.0.1:<port>/proxy/...` and
 * `http://127.0.0.1:<port>/api/capture/cover/...`) to the active browser origin
 * when accessed over LAN (e.g. phone/tablet remote or second streaming PC OBS).
 */
export function resolveLocalAssetUrl(rawUrl?: string | null): string | undefined {
  if (!rawUrl) return undefined;
  if (typeof window === "undefined" || isTauriRuntime()) {
    return rawUrl;
  }
  const { protocol, host, origin } = window.location;
  const isDevOrTauri =
    !host ||
    host.endsWith("localhost:1420") ||
    host.endsWith("tauri.localhost") ||
    host === "tauri.localhost";
  if ((protocol !== "http:" && protocol !== "https:") || isDevOrTauri) {
    return rawUrl;
  }
  try {
    const parsed = new URL(rawUrl);
    if (
      (parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost") &&
      (parsed.pathname.startsWith("/proxy/") || parsed.pathname.startsWith("/api/capture/cover/"))
    ) {
      return `${origin}${parsed.pathname}${parsed.search}`;
    }
  } catch {
    // keep rawUrl if not an absolute URL
  }
  return rawUrl;
}

export function resolveMediaProxyUrl(rawUrl?: string | null): string | undefined {
  return resolveLocalAssetUrl(rawUrl);
}

/**
 * Build a backend `/proxy/image?url=...` URL for hotlink-protected external covers,
 * automatically using `window.location.origin` when accessed over LAN / Dual-PC OBS.
 */
export function buildImageProxyUrl(rawUrl: string, serverPort = 29580): string {
  const encoded = encodeURIComponent(rawUrl);
  if (typeof window !== "undefined" && !isTauriRuntime()) {
    const { protocol, host, origin } = window.location;
    const isDevOrTauri =
      !host ||
      host.endsWith("localhost:1420") ||
      host.endsWith("tauri.localhost") ||
      host === "tauri.localhost";
    if ((protocol === "http:" || protocol === "https:") && !isDevOrTauri) {
      return `${origin}/proxy/image?url=${encoded}`;
    }
  }
  return `http://127.0.0.1:${serverPort}/proxy/image?url=${encoded}`;
}

/**
 * Smooth raised-cosine pause fade-out & gentle resume fade-in controller for HTML5 `<video>`.
 * Matches the Rust NativeAudioPlayer & MpvIpcPlayer pause fade curve with zero audio clicks,
 * seamless mid-fade reversal on rapid pause/resume, and an `isFadingOut()` guard so progress
 * / ended callbacks and stall watchdogs never misfire during the fade-out tail.
 */
export class VideoFadeController {
  private rafId: number | null = null;
  private mode: "idle" | "fading_out" | "fading_in" = "idle";
  private targetVolume = 1;
  private muted = false;

  private static clampVol(v: number): number {
    if (!Number.isFinite(v)) return 0;
    return v < 0 ? 0 : v > 1 ? 1 : v;
  }

  public isFadingOut(): boolean {
    return this.mode === "fading_out";
  }

  public cancel(): void {
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    this.mode = "idle";
  }

  /**
   * Update live target volume / mute without cancelling an in-progress fade.
   */
  public setTargetVolume(
    video: HTMLVideoElement | null,
    targetVol: number,
    muted: boolean,
  ): void {
    this.targetVolume = VideoFadeController.clampVol(targetVol);
    this.muted = muted;
    if (!video) return;
    if (this.mode === "idle") {
      video.muted = muted;
      video.volume = muted ? 0 : this.targetVolume;
    } else if (muted) {
      video.muted = true;
      video.volume = 0;
    }
  }

  /**
   * Raised-cosine fade-out from current volume to 0 over `fadeMs`, then pause `<video>`.
   */
  public fadeOutAndPause(video: HTMLVideoElement, fadeMs: number): void {
    this.cancel();
    const clampedMs = Math.max(0, Math.min(1500, Math.round(fadeMs || 0)));
    if (clampedMs <= 0 || video.paused || video.muted || video.volume <= 0.002) {
      video.pause();
      return;
    }

    const startVol = VideoFadeController.clampVol(video.volume);
    const startPerf = performance.now();
    this.mode = "fading_out";

    const step = (now: number) => {
      if (this.mode !== "fading_out") return;
      const t = Math.min(1, Math.max(0, (now - startPerf) / clampedMs));
      const gain = 0.5 * (1 + Math.cos(Math.PI * t));
      video.volume = VideoFadeController.clampVol(startVol * gain);

      if (t >= 1 || video.paused) {
        this.rafId = null;
        this.mode = "idle";
        video.pause();
        video.volume = this.muted ? 0 : this.targetVolume;
        return;
      }
      this.rafId = requestAnimationFrame(step);
    };

    this.rafId = requestAnimationFrame(step);
  }

  /**
   * Play/resume `<video>` with optional gentle raised-cosine fade-in (`min(fadeMs, 250ms)`).
   * If called while a pause fade-out is still running, seamlessly reverses from current volume.
   */
  public playWithOptionalFadeIn(
    video: HTMLVideoElement,
    targetVol: number,
    muted: boolean,
    fadeMs: number,
    allowMutedFallback = false,
  ): void {
    const wasFadingOut = this.mode === "fading_out";
    const startVol = wasFadingOut ? VideoFadeController.clampVol(video.volume) : 0;
    this.cancel();

    this.targetVolume = VideoFadeController.clampVol(targetVol);
    this.muted = muted;
    const resumeMs = Math.min(Math.max(0, Math.round(fadeMs || 0)), 250);

    const startPlay = () => {
      video.play().catch((err) => {
        if (allowMutedFallback && !video.muted && err && String(err.name) === "NotAllowedError") {
          video.muted = true;
          video.play().catch(() => {});
        }
      });
    };

    if (muted || resumeMs <= 0 || this.targetVolume <= 0.002) {
      video.muted = muted;
      video.volume = muted ? 0 : this.targetVolume;
      startPlay();
      return;
    }

    video.muted = false;
    video.volume = startVol;
    startPlay();

    const startPerf = performance.now();
    this.mode = "fading_in";

    const step = (now: number) => {
      if (this.mode !== "fading_in") return;
      if (this.muted) {
        video.muted = true;
        video.volume = 0;
        this.rafId = null;
        this.mode = "idle";
        return;
      }
      const t = Math.min(1, Math.max(0, (now - startPerf) / resumeMs));
      const curve = 0.5 * (1 - Math.cos(Math.PI * t));
      video.volume = VideoFadeController.clampVol(
        startVol + (this.targetVolume - startVol) * curve,
      );
      if (t >= 1) {
        video.volume = this.targetVolume;
        this.rafId = null;
        this.mode = "idle";
        return;
      }
      this.rafId = requestAnimationFrame(step);
    };

    this.rafId = requestAnimationFrame(step);
  }
}
