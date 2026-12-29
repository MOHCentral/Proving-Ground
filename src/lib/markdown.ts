// SPDX-License-Identifier: GPL-3.0-only

import DOMPurify from "dompurify";
import { marked } from "marked";

export function renderSafeMarkdown(markdown: string): string {
  const source = markdown.trim();
  if (!source) {
    return "";
  }
  const rawHtml = marked.parse(source, { gfm: true, breaks: true }) as string;
  return DOMPurify.sanitize(rawHtml, {
    USE_PROFILES: { html: true },
    FORBID_TAGS: ["script", "style", "iframe", "object", "embed"],
  });
}

export function formatShortSha(sha: string): string {
  return sha.length > 8 ? sha.slice(0, 8) : sha;
}

export function formatRelativeDate(iso: string): string {
  if (!iso) {
    return "";
  }
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  return date.toLocaleString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function formatBytesMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
