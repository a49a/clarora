import { useCallback, useRef, useState } from "react";
import { PanResponder, Text, View } from "react-native";
import { useAppTheme } from "../../ui/ThemeContext";
import { makeListeningStyles } from "../../ui/listeningStyles";

export function ABTimelineBar(props: {
  durationMs: number;
  startMs: number;
  endMs: number;
  onChange: (which: "A" | "B", ms: number) => void;
}) {
  const { theme } = useAppTheme();
  const [width, setWidth] = useState(0);
  const dragRef = useRef<"A" | "B" | null>(null);
  const trackRef = useRef<any>(null);
  // Absolute window X of the track. Touch events on the handles report
  // locationX relative to the handle view itself, which made the B handle
  // impossible to grab — so always compute from pageX instead.
  const trackXRef = useRef(0);
  const stateRef = useRef({ durationMs: 0, startMs: 0, endMs: 0, width: 0 });
  stateRef.current = {
    durationMs: props.durationMs,
    startMs: props.startMs,
    endMs: props.endMs,
    width,
  };
  const onChangeRef = useRef(props.onChange);
  onChangeRef.current = props.onChange;

  const measureTrack = useCallback(() => {
    trackRef.current?.measureInWindow?.((x: number) => {
      if (typeof x === "number") trackXRef.current = x;
    });
  }, []);

  const pan = useRef(
    PanResponder.create({
      onStartShouldSetPanResponder: () => true,
      onMoveShouldSetPanResponder: () => true,
      onPanResponderGrant: (e: any) => {
        const s = stateRef.current;
        measureTrack();
        if (s.width <= 0 || s.durationMs <= 0) return;
        const x = Math.max(0, Math.min(s.width, e.nativeEvent.pageX - trackXRef.current));
        const aX = (s.startMs / s.durationMs) * s.width;
        const bX = (s.endMs / s.durationMs) * s.width;
        dragRef.current = Math.abs(x - aX) <= Math.abs(x - bX) ? "A" : "B";
        onChangeRef.current(dragRef.current, Math.max(0, Math.min(s.durationMs, (x / s.width) * s.durationMs)));
      },
      onPanResponderMove: (e: any) => {
        const s = stateRef.current;
        if (!dragRef.current || s.width <= 0 || s.durationMs <= 0) return;
        const x = Math.max(0, Math.min(s.width, e.nativeEvent.pageX - trackXRef.current));
        onChangeRef.current(dragRef.current, Math.max(0, Math.min(s.durationMs, (x / s.width) * s.durationMs)));
      },
    })
  ).current;

  const styles = makeListeningStyles(theme);
  const aPct = props.durationMs > 0 ? Math.min(100, (props.startMs / props.durationMs) * 100) : 0;
  const bPct = props.durationMs > 0 ? Math.min(100, (props.endMs / props.durationMs) * 100) : 100;

  return (
    <View
      ref={trackRef}
      {...pan.panHandlers}
      onLayout={(e) => {
        setWidth(e.nativeEvent.layout.width);
        measureTrack();
      }}
      style={styles.abTrack}
    >
      <View
        style={[
          styles.abRange,
          {
            left: `${aPct}%`,
            width: `${Math.max(0, bPct - aPct)}%`,
          },
        ]}
      />
      <View style={[styles.abHandle, { left: `${aPct}%` }]}>
        <View style={[styles.abLine, { backgroundColor: theme.accent }]} />
        <Text style={[styles.abArrow, { color: theme.accent }]}>▶</Text>
      </View>
      <View style={[styles.abHandleB, { left: `${bPct}%` }]}>
        <Text style={[styles.abArrow, { color: theme.accent }]}>◀</Text>
        <View style={[styles.abLine, { backgroundColor: theme.accent }]} />
      </View>
    </View>
  );
}
