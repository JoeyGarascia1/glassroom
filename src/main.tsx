import React from "react";
import ReactDOM from "react-dom/client";
import "./styles/tokens.css";
import "./styles/liquid-glass.css";
import App from "./App";
import { ErrorBoundary, WindowFailed } from "./components/ErrorBoundary";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <ErrorBoundary instead={(error) => <WindowFailed error={error} />}>
      <App />
    </ErrorBoundary>
  </React.StrictMode>
);
