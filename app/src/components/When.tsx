// A point in time: shown as a relative time, with the exact time in the signed-in user's time
// zone on hover (build spec N-5, N-17: `time_zone` is inherited from the user's hub chain and
// the cluster when the user has none of their own).
import { exactTime, relTime } from "../lib/health";

export function When({ at, testid }: { at?: string | null; testid?: string }) {
  if (!at) return null;
  const exact = exactTime(at);
  return <span title={exact} data-exact={exact} data-testid={testid}>{relTime(at)}</span>;
}
