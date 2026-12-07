import React from "react";

export const Tooltip: React.FC<{
  children?: React.ReactNode;
  content?: React.ReactNode;
  text?: string;
  className?: string;
}> = ({ children }) => <>{children}</>;
