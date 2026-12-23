import React, { useEffect, useState } from "react";
import { elapsed } from "../lib/time";

/** Counts the seconds since a moment, on its own, so nothing around it is drawn again */
export const Clock: React.FC<{ since: number; expectedMs?: number }> = ({ since, expectedMs }) => {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const text = elapsed(now - since, expectedMs);
  return text ? <>{` · ${text}`}</> : null;
};
