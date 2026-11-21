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
