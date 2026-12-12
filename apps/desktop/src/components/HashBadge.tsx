import React from "react";
import type { TaskRecord } from "../types";

export const HashBadge: React.FC<{ task: TaskRecord }> = ({ task }) => {
  if (!task.expected_sha256) return null;
  const wrong = !!task.sha256 && !task.hash_verified;
  if (!task.hash_verified && !wrong) return null;
  return <span className={`pill ${task.hash_verified ? "completed" : "failed"} hash-badge`}
    title={`Mong đợi: ${task.expected_sha256}\nNhận: ${task.sha256 ?? "—"}`}>
    {task.hash_verified ? "SHA OK" : "SHA sai"}
  </span>;
};
