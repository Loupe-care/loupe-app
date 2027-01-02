import type { PreviewFramePacket } from "./types";

export type DemosaicGammaMode = "sqrt" | "srgb" | "linear";

export interface DemosaicRenderOptions {
  /** Sensor X offset relative to full VD16GZ array (default 0). */
  originX?: number;
  /** Sensor Y offset relative to full VD16GZ array (default 2 for VENC 1120x1360 preview). */
  originY?: number;
  /** Fraction of IR subtracted from R, G, and B (default 0.375 = 3/8). */
  irSubtractWeight?: number;
  /** Output transfer curve (default "sqrt", matching firmware loupe_jpeg.c). */
  gammaMode?: DemosaicGammaMode;
}

const VERT_SRC = `#version 300 es
precision highp float;
const vec2 POS[4] = vec2[4](
  vec2(-1.0, -1.0),
  vec2( 1.0, -1.0),
  vec2(-1.0,  1.0),
  vec2( 1.0,  1.0)
);
out vec2 v_uv;
void main() {
  vec2 p = POS[gl_VertexID];
  v_uv = vec2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
  gl_Position = vec4(p, 0.0, 1.0);
}
`;

const FRAG_RAW_CFA_SRC = `#version 300 es
precision highp float;
precision highp int;

uniform sampler2D u_tex;
uniform ivec2 u_size;
uniform ivec2 u_origin;
uniform float u_irWeight;
uniform int u_gammaMode; // 0=sqrt, 1=srgb, 2=linear

in vec2 v_uv;
out vec4 fragColor;

int mirrorCfaCoord(int coord, int len) {
  if (coord < 0) {
    return min(coord + 4, len - 1);
  }
  if (coord >= len) {
    return max(coord - 4, 0);
  }
  return coord;
}

float fetchPx(ivec2 base, int dx, int dy) {
  int nx = mirrorCfaCoord(base.x + dx, u_size.x);
  int ny = mirrorCfaCoord(base.y + dy, u_size.y);
  return texelFetch(u_tex, ivec2(nx, ny), 0).r;
}

float applyGamma(float x) {
  float v = clamp(x, 0.0, 1.0);
  if (u_gammaMode == 0) {
    return sqrt(v);
  }
  if (u_gammaMode == 1) {
    return v <= 0.0031308 ? (12.92 * v) : (1.055 * pow(v, 1.0 / 2.4) - 0.055);
  }
  return v;
}

void main() {
  ivec2 px = clamp(ivec2(floor(v_uv * vec2(u_size))), ivec2(0), u_size - ivec2(1));
  int sx = (px.x + u_origin.x) & 3;
  int sy = (px.y + u_origin.y) & 3;
  bool syEven = (sy & 1) == 0;
  bool sxEven = (sx & 1) == 0;

  float c = fetchPx(px, 0, 0);
  float r = 0.0;
  float g = 0.0;
  float b = 0.0;
  float ir = 0.0;

  if (syEven && sxEven) {
    // Case A: G native
    g = c;
    ir = 0.5 * (fetchPx(px, -1, 0) + fetchPx(px, 1, 0));
    float rUp = 0.25 * (2.0 * fetchPx(px, 0, -1) + fetchPx(px, -2, 1) + fetchPx(px, 2, 1));
    float rDn = 0.25 * (2.0 * fetchPx(px, 0,  1) + fetchPx(px, -2, -1) + fetchPx(px, 2, -1));
    if (sy == sx) {
      r = rUp; b = rDn;
    } else {
      r = rDn; b = rUp;
    }
  } else if (syEven && !sxEven) {
    // Case B: IR native
    ir = c;
    g = 0.25 * (fetchPx(px, -1, 0) + fetchPx(px, 1, 0) + fetchPx(px, 0, -1) + fetchPx(px, 0, 1));
    float dMain = 0.5 * (fetchPx(px, -1, -1) + fetchPx(px, 1, 1));
    float dAnti = 0.5 * (fetchPx(px,  1, -1) + fetchPx(px, -1, 1));
    if ((sy ^ sx) == 1) {
      r = dMain; b = dAnti;
    } else {
      r = dAnti; b = dMain;
    }
  } else if (!syEven && !sxEven) {
    // Case C: G native
    g = c;
    ir = 0.5 * (fetchPx(px, 0, -1) + fetchPx(px, 0, 1));
    float rLt = 0.25 * (2.0 * fetchPx(px, -1, 0) + fetchPx(px,  1, -2) + fetchPx(px,  1, 2));
    float rRt = 0.25 * (2.0 * fetchPx(px,  1, 0) + fetchPx(px, -1, -2) + fetchPx(px, -1, 2));
    if (sy != sx) {
      r = rLt; b = rRt;
    } else {
      r = rRt; b = rLt;
    }
  } else {
    // Cases D & E: R native ((sy^sx)==3) or B native ((sy^sx)==1)
    g = 0.25 * (fetchPx(px, -1, 0) + fetchPx(px, 1, 0) + fetchPx(px, 0, -1) + fetchPx(px, 0, 1));
    ir = 0.25 * (fetchPx(px, -1, -1) + fetchPx(px, 1, -1) + fetchPx(px, -1, 1) + fetchPx(px, 1, 1));
    float opp = 0.25 * (fetchPx(px, -2, 0) + fetchPx(px, 2, 0) + fetchPx(px, 0, -2) + fetchPx(px, 0, 2));
    if ((sy ^ sx) == 3) {
      r = c; b = opp;
    } else {
      r = opp; b = c;
    }
  }

  float irSub = ir * u_irWeight;
  fragColor = vec4(
    applyGamma(r - irSub),
    applyGamma(g - irSub),
    applyGamma(b - irSub),
    1.0
  );
}
`;

const FRAG_PASSTHROUGH_SRC = `#version 300 es
precision highp float;
uniform sampler2D u_tex;
in vec2 v_uv;
out vec4 fragColor;
void main() {
  fragColor = texture(u_tex, v_uv);
}
`;

function compileShader(
  gl: WebGL2RenderingContext,
  type: number,
  source: string
): WebGLShader {
  const shader = gl.createShader(type);
  if (!shader) {
    throw new Error("Failed to create WebGL2 shader");
  }
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    const info = gl.getShaderInfoLog(shader) ?? "unknown shader error";
    gl.deleteShader(shader);
    throw new Error(`WebGL2 shader compile error: ${info}`);
  }
  return shader;
}

function createProgram(
  gl: WebGL2RenderingContext,
  vertSrc: string,
  fragSrc: string
): WebGLProgram {
  const vert = compileShader(gl, gl.VERTEX_SHADER, vertSrc);
  const frag = compileShader(gl, gl.FRAGMENT_SHADER, fragSrc);
  const prog = gl.createProgram();
  if (!prog) {
    gl.deleteShader(vert);
    gl.deleteShader(frag);
    throw new Error("Failed to create WebGL2 program");
  }
  gl.attachShader(prog, vert);
  gl.attachShader(prog, frag);
  gl.linkProgram(prog);
  gl.deleteShader(vert);
  gl.deleteShader(frag);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    const info = gl.getProgramInfoLog(prog) ?? "unknown link error";
    gl.deleteProgram(prog);
    throw new Error(`WebGL2 program link error: ${info}`);
  }
  return prog;
}

function gammaModeToInt(mode: DemosaicGammaMode): number {
  switch (mode) {
    case "sqrt":
      return 0;
    case "srgb":
      return 1;
    case "linear":
      return 2;
  }
}

/**
 * Hardware-accelerated WebGL2 renderer for Loupe Strategy B `VD16GZ` raw-CFA
 * preview frames (with Canvas2D fallback for pre-demosaiced `rgba8` or standard JPEGs).
 */
export class StrategyBDemosaicRenderer {
  private readonly canvas: HTMLCanvasElement;
  private readonly gl: WebGL2RenderingContext | null;
  private readonly ctx2d: CanvasRenderingContext2D | null;
  private rawProgram: WebGLProgram | null = null;
  private passProgram: WebGLProgram | null = null;
  private texture: WebGLTexture | null = null;
  private vao: WebGLVertexArrayObject | null = null;
  private options: Required<DemosaicRenderOptions>;
  private h264Decoder: VideoDecoder | null = null;
  private h264GotKeyframe = false;
  private h264TsUs = 0;
  private raw8Scratch: Uint8Array<ArrayBuffer> | null = null;

  constructor(canvas: HTMLCanvasElement, options?: DemosaicRenderOptions) {
    this.canvas = canvas;
    this.options = {
      originX: options?.originX ?? 0,
      originY: options?.originY ?? 2,
      irSubtractWeight: options?.irSubtractWeight ?? 0.375,
      gammaMode: options?.gammaMode ?? "sqrt",
    };

    const gl = canvas.getContext("webgl2", {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: false,
    });
    if (gl) {
      this.gl = gl;
      this.ctx2d = null;
      this.rawProgram = createProgram(gl, VERT_SRC, FRAG_RAW_CFA_SRC);
      this.passProgram = createProgram(gl, VERT_SRC, FRAG_PASSTHROUGH_SRC);
      this.texture = gl.createTexture();
      this.vao = gl.createVertexArray();
      gl.bindTexture(gl.TEXTURE_2D, this.texture);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    } else {
      this.gl = null;
      this.ctx2d = canvas.getContext("2d");
    }
  }

  public setOptions(options: DemosaicRenderOptions): void {
    this.options = { ...this.options, ...options };
  }

  public get usesWebGL2(): boolean {
    return this.gl !== null;
  }

  public async renderFrame(frame: PreviewFramePacket): Promise<void> {
    if (frame.encoding === "rgba8") {
      this.renderRgba(frame.payload, frame.width, frame.height);
      return;
    }
    if (frame.encoding === "raw8") {
      this.renderRaw8(frame.payload, frame.width, frame.height);
      return;
    }
    if (frame.encoding === "raw8_lossless") {
      this.renderRaw8Lossless(frame.payload);
      return;
    }
    if (frame.encoding === "h264") {
      this.renderH264(frame);
      return;
    }

    const copy = new Uint8Array(frame.payload.byteLength);
    copy.set(frame.payload);
    const blob = new Blob([copy], { type: "image/jpeg" });

    if (typeof createImageBitmap === "function") {
      try {
        const bitmap = await createImageBitmap(blob, {
          colorSpaceConversion: "none",
          premultiplyAlpha: "none",
        });
        try {
          this.renderBitmap(bitmap, frame.isRawCfa);
          return;
        } finally {
          bitmap.close();
        }
      } catch {
        try {
          const bitmap = await createImageBitmap(blob);
          try {
            this.renderBitmap(bitmap, frame.isRawCfa);
            return;
          } finally {
            bitmap.close();
          }
        } catch {
          // Fall through to HTMLImageElement decode for WebKit compatibility
        }
      }
    }

    const url = URL.createObjectURL(blob);
    try {
      const img = new Image();
      img.src = url;
      await img.decode();
      this.renderImageSource(img, img.naturalWidth, img.naturalHeight, frame.isRawCfa);
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  public renderBitmap(bitmap: ImageBitmap, isRawCfa: boolean): void {
    this.renderImageSource(bitmap, bitmap.width, bitmap.height, isRawCfa);
  }

  private renderImageSource(
    source: TexImageSource & CanvasImageSource,
    width: number,
    height: number,
    isRawCfa: boolean
  ): void {
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }

    if (this.gl && this.texture && this.vao && this.rawProgram && this.passProgram) {
      const gl = this.gl;
      gl.viewport(0, 0, width, height);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, this.texture);
      gl.texImage2D(
        gl.TEXTURE_2D,
        0,
        gl.RGBA,
        gl.RGBA,
        gl.UNSIGNED_BYTE,
        source
      );

      if (isRawCfa) {
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
        gl.useProgram(this.rawProgram);
        gl.uniform1i(gl.getUniformLocation(this.rawProgram, "u_tex"), 0);
        gl.uniform2i(
          gl.getUniformLocation(this.rawProgram, "u_size"),
          width,
          height
        );
        gl.uniform2i(
          gl.getUniformLocation(this.rawProgram, "u_origin"),
          this.options.originX,
          this.options.originY
        );
        gl.uniform1f(
          gl.getUniformLocation(this.rawProgram, "u_irWeight"),
          this.options.irSubtractWeight
        );
        gl.uniform1i(
          gl.getUniformLocation(this.rawProgram, "u_gammaMode"),
          gammaModeToInt(this.options.gammaMode)
        );
      } else {
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
        gl.useProgram(this.passProgram);
        gl.uniform1i(gl.getUniformLocation(this.passProgram, "u_tex"), 0);
      }

      gl.bindVertexArray(this.vao);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      return;
    }

    if (this.ctx2d) {
      this.ctx2d.drawImage(source, 0, 0);
    }
  }

  public renderRaw8(
    raw8: Uint8Array<ArrayBuffer>,
    width: number,
    height: number
  ): void {
    if (width <= 0 || height <= 0 || raw8.byteLength < width * height) {
      return;
    }
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }

    if (this.gl && this.texture && this.vao && this.rawProgram) {
      const gl = this.gl;
      gl.viewport(0, 0, width, height);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, this.texture);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texImage2D(
        gl.TEXTURE_2D,
        0,
        gl.R8,
        width,
        height,
        0,
        gl.RED,
        gl.UNSIGNED_BYTE,
        raw8
      );
      gl.useProgram(this.rawProgram);
      gl.uniform1i(gl.getUniformLocation(this.rawProgram, "u_tex"), 0);
      gl.uniform2i(gl.getUniformLocation(this.rawProgram, "u_size"), width, height);
      gl.uniform2i(
        gl.getUniformLocation(this.rawProgram, "u_origin"),
        this.options.originX,
        this.options.originY
      );
      gl.uniform1f(
        gl.getUniformLocation(this.rawProgram, "u_irWeight"),
        this.options.irSubtractWeight
      );
      gl.uniform1i(
        gl.getUniformLocation(this.rawProgram, "u_gammaMode"),
        gammaModeToInt(this.options.gammaMode)
      );
      gl.bindVertexArray(this.vao);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      return;
    }

    if (this.ctx2d) {
      const count = width * height;
      const rgba = new Uint8ClampedArray(count * 4);
      for (let i = 0; i < count; i++) {
        const y = raw8[i];
        const o = i * 4;
        rgba[o] = y;
        rgba[o + 1] = y;
        rgba[o + 2] = y;
        rgba[o + 3] = 255;
      }
      this.ctx2d.putImageData(new ImageData(rgba, width, height), 0, 0);
    }
  }

  public renderRgba(
    rgba: Uint8Array<ArrayBuffer>,
    width: number,
    height: number
  ): void {
    if (width <= 0 || height <= 0) {
      return;
    }
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }

    if (this.gl && this.texture && this.vao && this.passProgram) {
      const gl = this.gl;
      gl.viewport(0, 0, width, height);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, this.texture);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texImage2D(
        gl.TEXTURE_2D,
        0,
        gl.RGBA,
        width,
        height,
        0,
        gl.RGBA,
        gl.UNSIGNED_BYTE,
        rgba
      );
      gl.useProgram(this.passProgram);
      gl.uniform1i(gl.getUniformLocation(this.passProgram, "u_tex"), 0);
      gl.bindVertexArray(this.vao);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      return;
    }

    if (this.ctx2d) {
      const clamped = new Uint8ClampedArray(
        rgba.buffer,
        rgba.byteOffset,
        width * height * 4
      );
      const imageData = new ImageData(clamped, width, height);
      this.ctx2d.putImageData(imageData, 0, 0);
    }
  }

  private renderRaw8Lossless(payload: Uint8Array<ArrayBuffer>): void {
    const len = payload.byteLength;
    if (len < 4) return;
    const width = payload[0] | (payload[1] << 8);
    const height = payload[2] | (payload[3] << 8);
    if (width === 0 || (width & 15) !== 0 || height === 0 || width > 4096 || height > 4096) {
      return;
    }
    const needed = width * height;
    if (!this.raw8Scratch || this.raw8Scratch.byteLength !== needed) {
      this.raw8Scratch = new Uint8Array(new ArrayBuffer(needed));
    }
    const out = this.raw8Scratch;
    const blocksPerRow = width >> 4;
    const tagBytes = (blocksPerRow + 3) >> 2;
    let pos = 4;

    for (let y = 0; y < height; y++) {
      if (pos + tagBytes > len) return;
      const tagBase = pos;
      pos += tagBytes;
      const rowOff = y * width;
      const hasUp4 = y >= 4;
      const up4Row = hasUp4 ? (y - 4) * width : 0;

      for (let b = 0; b < blocksPerRow; b++) {
        const tag = (payload[tagBase + (b >> 2)] >> ((b & 3) * 2)) & 3;
        const bx = b << 4;
        const dst = rowOff + bx;

        // Decode 16 zigzag residuals directly into `out[dst..dst+16]` as temporary storage
        if (tag === 0) {
          if (pos + 4 > len) return;
          for (let j = 0; j < 4; j++) {
            const v = payload[pos++];
            const o = dst + (j << 2);
            out[o] = v & 3;
            out[o + 1] = (v >> 2) & 3;
            out[o + 2] = (v >> 4) & 3;
            out[o + 3] = (v >> 6) & 3;
          }
        } else if (tag === 1) {
          if (pos + 6 > len) return;
          const w0 = payload[pos] | (payload[pos + 1] << 8) | (payload[pos + 2] << 16);
          const w1 = payload[pos + 3] | (payload[pos + 4] << 8) | (payload[pos + 5] << 16);
          pos += 6;
          for (let j = 0; j < 8; j++) {
            out[dst + j] = (w0 >>> (j * 3)) & 7;
            out[dst + 8 + j] = (w1 >>> (j * 3)) & 7;
          }
        } else if (tag === 2) {
          if (pos + 8 > len) return;
          for (let j = 0; j < 8; j++) {
            const v = payload[pos++];
            const o = dst + (j << 1);
            out[o] = v & 15;
            out[o + 1] = v >> 4;
          }
        } else {
          if (pos + 16 > len) return;
          out.set(payload.subarray(pos, pos + 16), dst);
          pos += 16;
        }

        // Unzigzag + 2-D same-channel prediction in place
        if (b === 0) {
          for (let i = 0; i < 4; i++) {
            const z = out[dst + i];
            const d = (z >>> 1) ^ -(z & 1);
            const pred = hasUp4 ? out[up4Row + i] : 128;
            out[dst + i] = (pred + d) & 255;
          }
          if (hasUp4) {
            for (let i = 4; i < 16; i++) {
              const z = out[dst + i];
              const d = (z >>> 1) ^ -(z & 1);
              const pred = (out[dst + i - 4] + out[up4Row + i]) >> 1;
              out[dst + i] = (pred + d) & 255;
            }
          } else {
            for (let i = 4; i < 16; i++) {
              const z = out[dst + i];
              const d = (z >>> 1) ^ -(z & 1);
              out[dst + i] = (out[dst + i - 4] + d) & 255;
            }
          }
        } else if (hasUp4) {
          const up = up4Row + bx;
          for (let i = 0; i < 16; i++) {
            const z = out[dst + i];
            const d = (z >>> 1) ^ -(z & 1);
            const pred = (out[dst + i - 4] + out[up + i]) >> 1;
            out[dst + i] = (pred + d) & 255;
          }
        } else {
          for (let i = 0; i < 16; i++) {
            const z = out[dst + i];
            const d = (z >>> 1) ^ -(z & 1);
            out[dst + i] = (out[dst + i - 4] + d) & 255;
          }
        }
      }
    }

    this.renderRaw8(out, width, height);
  }

  private renderH264(frame: PreviewFramePacket): void {
    if (typeof VideoDecoder === "undefined" || typeof EncodedVideoChunk === "undefined") {
      return;
    }
    if (!this.h264Decoder || this.h264Decoder.state === "closed") {
      this.h264GotKeyframe = false;
      this.h264TsUs = 0;
      const decoder = new VideoDecoder({
        output: (vf: VideoFrame) => {
          try {
            const w = vf.displayWidth || vf.codedWidth || frame.width || 560;
            const h = vf.displayHeight || vf.codedHeight || frame.height || 672;
            this.renderImageSource(vf, w, h, false);
          } finally {
            vf.close();
          }
        },
        error: (err: DOMException) => {
          console.error("[loupe-app] WebCodecs H.264 decode error:", err);
          this.h264GotKeyframe = false;
        },
      });
      decoder.configure({
        codec: "avc1.42001F",
        codedWidth: frame.width || 560,
        codedHeight: frame.height || 672,
        optimizeForLatency: true,
      });
      this.h264Decoder = decoder;
    }

    if (!this.h264GotKeyframe) {
      if (!frame.isH264Keyframe) {
        return;
      }
      this.h264GotKeyframe = true;
    }

    const chunk = new EncodedVideoChunk({
      type: frame.isH264Keyframe ? "key" : "delta",
      timestamp: this.h264TsUs,
      data: frame.payload,
    });
    this.h264TsUs += 33333;
    this.h264Decoder.decode(chunk);
  }

  public dispose(): void {
    if (this.h264Decoder && this.h264Decoder.state !== "closed") {
      try {
        this.h264Decoder.close();
      } catch {
        // Ignore close errors during teardown
      }
    }
    this.h264Decoder = null;
    this.h264GotKeyframe = false;
    if (this.gl) {
      if (this.texture) this.gl.deleteTexture(this.texture);
      if (this.vao) this.gl.deleteVertexArray(this.vao);
      if (this.rawProgram) this.gl.deleteProgram(this.rawProgram);
      if (this.passProgram) this.gl.deleteProgram(this.passProgram);
      this.texture = null;
      this.vao = null;
      this.rawProgram = null;
      this.passProgram = null;
    }
  }
}
