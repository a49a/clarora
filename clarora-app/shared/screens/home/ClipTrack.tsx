import { useCallback, useRef, useState } from "react";
import { PanResponder, View } from "react-native";
import { useAppTheme } from "../../ui/ThemeContext";
import { makeStyles } from "./styles";

/** Audio track for a clip card: click/drag anywhere to play from that
 *  point; fill + playhead line show progress. Coordinates use pageX and
 *  the track's absolute window position — locationX is relative to the
 *  view under the touch and unreliable here. */
export function ClipTrack(props: {
  clipDurMs: number;
  posRelMs: number;
  onSeek: (relMs: number) => void;
}) {
  const { theme } = useAppTheme();
  const [width, setWidth] = useState(0);
  const trackRef = useRef<any>(null);
  const trackXRef = useRef(0);
  const lastSeekRef = useRef(0);
  const stateRef = useRef({ clipDurMs: 0, width: 0 });
  stateRef.current = { clipDurMs: props.clipDurMs, width };
  const onSeekRef = useRef(props.onSeek);
  onSeekRef.current = props.onSeek;

  const measureTrack = useCallback(() => {
    trackRef.current?.measureInWindow?.((x: number) => {
      if (typeof x === "number") trackXRef.current = x;
    });
  }, []);

  const relFromEvent = (e: any) => {
    const s = stateRef.current;
    const x = Math.max(0, Math.min(s.width, e.nativeEvent.pageX - trackXRef.current));
    return (x / Math.max(1, s.width)) * s.clipDurMs;
  };

  const pan = useRef(
    PanResponder.create({
      onStartShouldSetPanResponder: () => true,
      onMoveShouldSetPanResponder: () => true,
      onPanResponderGrant: (e: any) => {
        measureTrack();
        if (stateRef.current.width <= 0 || stateRef.current.clipDurMs <= 0) return;
        lastSeekRef.current = Date.now();
        onSeekRef.current(relFromEvent(e));
      },
      onPanResponderMove: (e: any) => {
        const s = stateRef.current;
        if (s.width <= 0 || s.clipDurMs <= 0) return;
        // Throttle scrubbing so rapid move events don't stutter playback.
        const now = Date.now();
        if (now - lastSeekRef.current < 180) return;
        lastSeekRef.current = now;
        onSeekRef.current(relFromEvent(e));
      },
    })
  ).current;

  const styles = makeStyles(theme);
  const dur = Math.max(1, props.clipDurMs);
  const posPct = Math.min(100, Math.max(0, (props.posRelMs / dur) * 100));

  return (
    <View
      ref={trackRef}
      {...pan.panHandlers}
      onLayout={(e) => {
        setWidth(e.nativeEvent.layout.width);
        measureTrack();
      }}
      style={styles.clipTrack}
    >
      <View style={[styles.clipRange, { width: `${posPct}%` }]} />
      <View style={[styles.clipPlayhead, { left: `${posPct}%` }]} />
    </View>
  );
}
