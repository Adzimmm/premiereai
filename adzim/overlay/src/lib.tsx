// Helpers for overlays. Every overlay draws on a TRANSPARENT frame (no background unless it is a full-frame card):
// VideoKraf puts it on a track above the footage.
import React from 'react';
import {interpolate, spring, useCurrentFrame, useVideoConfig, Easing} from 'remotion';
import '@fontsource-variable/inter';
import '@fontsource-variable/playfair-display';
import '@fontsource/bebas-neue';

export const FONTS = {
  sans: "'Inter Variable', Inter, system-ui, sans-serif",
  serif: "'Playfair Display Variable', serif",
  display: "'Bebas Neue', Impact, sans-serif",
};

/** 1 unit = 1/1080 of the short side: author in a 1080-wide space and every size scales. */
export const useU = () => {
  const {width, height} = useVideoConfig();
  return Math.min(width, height) / 1080;
};

/** Seconds since the overlay began. */
export const useT = () => useCurrentFrame() / useVideoConfig().fps;

/** 0 to 1 spring that starts at `atSec`. */
export const useSpringIn = (atSec = 0, config = {damping: 18, stiffness: 160, mass: 0.8}) => {
  const frame = useCurrentFrame();
  const {fps} = useVideoConfig();
  return spring({frame: frame - Math.round(atSec * fps), fps, config});
};

/** 1 while shown, easing to 0 over the last `outSec` seconds (so every overlay leaves cleanly). */
export const useOut = (outSec = 0.25) => {
  const frame = useCurrentFrame();
  const {fps, durationInFrames} = useVideoConfig();
  return interpolate(frame, [durationInFrames - outSec * fps, durationInFrames], [1, 0], {
    extrapolateLeft: 'clamp', extrapolateRight: 'clamp', easing: Easing.in(Easing.cubic),
  });
};

/** Word-by-word reveal timed to speech: `words` carry their start in seconds RELATIVE to the overlay's start. */
export const Words: React.FC<{words: {w: string; s: number}[]; style?: React.CSSProperties; rise?: number}> = ({words, style, rise = 24}) => {
  const frame = useCurrentFrame();
  const {fps} = useVideoConfig();
  const u = useU();
  return (
    <span style={style}>
      {words.map((x, i) => {
        const p = spring({frame: frame - Math.round(x.s * fps), fps, config: {damping: 16, stiffness: 180}});
        return (
          <span key={i} style={{display: 'inline-block', opacity: p, transform: `translateY(${(1 - p) * rise * u}px)`, marginRight: '0.28em'}}>
            {x.w}
          </span>
        );
      })}
    </span>
  );
};

/** A box in fractions of the frame (x, y, w, h from 0 to 1), as the plan's boxes are. */
export const Box: React.FC<{box: {x: number; y: number; w: number; h: number}; children?: React.ReactNode; style?: React.CSSProperties}> = ({box, children, style}) => (
  <div style={{position: 'absolute', left: `${box.x * 100}%`, top: `${box.y * 100}%`, width: `${box.w * 100}%`, height: `${box.h * 100}%`, display: 'flex', alignItems: 'center', justifyContent: 'center', ...style}}>
    {children}
  </div>
);

// ---------------------------------------------------------------- paper cutout style (styles/paper-cutout.md)

export const WISER = {blue: '#3B68D1', yellow: '#EBC317', navy: '#192D4D', black: '#080D12', paper: '#ECECEC', white: '#FFFFFF'};

/** A torn edge as a CSS clip-path: jagged top and bottom, stable for a given seed. */
export const tornClip = (seed = 1, teeth = 28, depth = 7) => {
  let s = seed * 9301 + 49297;
  const rnd = () => ((s = (s * 9301 + 49297) % 233280) / 233280);
  const top = Array.from({length: teeth + 1}, (_, i) => `${(i / teeth) * 100}% ${rnd() * depth}%`);
  const bottom = Array.from({length: teeth + 1}, (_, i) => `${100 - (i / teeth) * 100}% ${100 - rnd() * depth}%`);
  return `polygon(${[...top, ...bottom].join(',')})`;
};

/** Heavy caps on a torn paper strip, slightly rotated. `accent` words (by index) take `accentColor`. */
export const TornLabel: React.FC<{text: string; bg?: string; color?: string; accent?: number[]; accentColor?: string;
  size?: number; rotate?: number; seed?: number; style?: React.CSSProperties}> =
  ({text, bg = WISER.navy, color = WISER.white, accent = [], accentColor = WISER.yellow, size = 72, rotate = -2, seed = 3, style}) => {
  const u = useU();
  return (
    <div style={{display: 'inline-block', transform: `rotate(${rotate}deg)`, filter: `drop-shadow(0 ${6 * u}px ${10 * u}px rgba(0,0,0,.35))`, ...style}}>
      <div style={{background: bg, clipPath: tornClip(seed), padding: `${size * 0.28 * u}px ${size * 0.45 * u}px`,
                   fontFamily: FONTS.display, fontSize: size * u, lineHeight: 1, color, letterSpacing: 0.5 * u, whiteSpace: 'nowrap'}}>
        {text.split(' ').map((w, i) => <span key={i} style={{color: accent.includes(i) ? accentColor : color}}>{w}{' '}</span>)}
      </div>
    </div>
  );
};

/** A paper cutout: thick white border around whatever it holds (an <Img>, shapes), with a soft shadow. */
export const Cutout: React.FC<{children: React.ReactNode; border?: number; style?: React.CSSProperties}> = ({children, border = 10, style}) => {
  const u = useU(); const b = border * u;
  const ring = [[b, 0], [-b, 0], [0, b], [0, -b], [b * 0.7, b * 0.7], [-b * 0.7, b * 0.7], [b * 0.7, -b * 0.7], [-b * 0.7, -b * 0.7]]
    .map(([x, y]) => `drop-shadow(${x}px ${y}px 0 #fff)`).join(' ');
  return <div style={{filter: `${ring} drop-shadow(0 ${12 * u}px ${18 * u}px rgba(0,0,0,.35))`, ...style}}>{children}</div>;
};

/** Paper grain over the whole frame (keep opacity low). */
export const PaperGrain: React.FC<{opacity?: number}> = ({opacity = 0.12}) => (
  <svg style={{position: 'absolute', inset: 0, width: '100%', height: '100%', opacity, mixBlendMode: 'multiply', pointerEvents: 'none'}}>
    <filter id="grain"><feTurbulence type="fractalNoise" baseFrequency="0.9" numOctaves="3" stitchTiles="stitch" /><feColorMatrix type="saturate" values="0" /></filter>
    <rect width="100%" height="100%" filter="url(#grain)" />
  </svg>
);

/** Halftone dots (a print look), e.g. over a flat background or a cutout. */
export const Halftone: React.FC<{color?: string; size?: number; opacity?: number; style?: React.CSSProperties}> = ({color = '#000', size = 9, opacity = 0.08, style}) => {
  const u = useU();
  return <div style={{position: 'absolute', inset: 0, opacity, pointerEvents: 'none',
    backgroundImage: `radial-gradient(${color} 22%, transparent 24%)`, backgroundSize: `${size * u}px ${size * u}px`, ...style}} />;
};
