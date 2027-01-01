import type { ImapMsg, MessageView } from "./types";

export const emailOf = (from: string) => (/<([^>]+)>/.exec(from)?.[1] ?? from).trim().toLowerCase();

export function toView(m: ImapMsg): MessageView {
  return {
    id: String(m.uid), from: m.from, fromEmail: emailOf(m.from), mine: false, dateMs: m.dateMs,
    body: m.text, htmlOnly: !m.text && !!m.html, html: m.html, attachments: [], to: m.to, cc: m.cc,
    replyTo: m.replyTo, messageId: m.messageId, references: m.references, risk: m.risk ?? { level: "none", score: 0, reasons: [] },
    unsubscribe: m.unsubscribe ?? null,
    auth: m.auth ?? "unknown",
  };
}
