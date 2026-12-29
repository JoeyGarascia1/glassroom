import React from "react";
import { api } from "../api";

/** Shows something else instead of `children` when drawing them fails. Without one, React takes
 *  the whole window away. It tries again when `of` changes, as while an answer is written. */
export class ErrorBoundary extends React.Component<
  { children: React.ReactNode; of?: string; instead: (error: unknown) => React.ReactNode },
  { failed: boolean; error: unknown }
> {
  state = { failed: false, error: null as unknown };

  static getDerivedStateFromError(error: unknown) {
    return { failed: true, error };
  }

  componentDidUpdate(before: { of?: string }) {
    if (this.state.failed && before.of !== this.props.of) this.setState({ failed: false });
  }

  render() {
    return this.state.failed ? this.props.instead(this.state.error) : this.props.children;
  }
}

const reload = () => window.location.reload();

/** The error stays on the screen and isn't logged, because it can hold words from a chat. */
export const WindowFailed: React.FC<{ error: unknown }> = ({ error }) => (
  <div className="window-failed" role="alert">
    <h1>This window ran into an error</h1>
    <p>Your chats are safe, and running jobs go on. If it happens again, open it without the chats.</p>
    <pre>{String(error)}</pre>
    <div className="setting-actions">
      <button type="button" className="pane-action-btn" onClick={reload}>
        Reload
      </button>
      <button
        type="button"
        className="pane-action-btn"
        onClick={() => {
          const closed = ["primaryChatId", "secondaryChatId"].map((key) => api.setUiState(key, null));
          void Promise.allSettled(closed).then(reload);
        }}
      >
        Reload without the open chats
      </button>
    </div>
  </div>
);
