import React from "react";
import ReactDOM from "react-dom/client";
import EffectStageApp from "./folia-effect/EffectStageApp";
import "./index.css";

ReactDOM.createRoot(document.getElementById("effect-root")!).render(
  <React.StrictMode>
    <EffectStageApp />
  </React.StrictMode>,
);
