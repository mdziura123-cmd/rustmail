export interface AppInfo {
  name: string;
  version: string;
  platform: string;
  appimage: boolean;
}

/** Android: czy system pozwala pokazywać powiadomienia i czy kategoria „Nowa poczta” jest włączona. */
export interface NotifyStatus {
  allowed: boolean;
  channel: boolean;
  /** Oszczędzanie baterii wyłączone dla RustMail. */
  battery: boolean;
  /** Producent z osobną listą aplikacji, które mogą działać w tle: xiaomi, huawei albo pusty. */
  maker: string;
  /** Ostatnie sprawdzenie w tle (ms, 0 = jeszcze nie było) i jego błąd. */
  lastAt: number;
  lastError: string;
}

/** Android: praca w tle – od razu (stałe połączenie), co ok. 15 minut albo wyłączona. */
export type BgMode = "instant" | "periodic" | "hourly" | "off";

export interface AuthStatus {
  configured: boolean;
  builtin?: boolean;
  email: string | null;
  needsReauth?: boolean;
}

export interface Risk {
  level: "none" | "warn" | "high";
  score: number;
  reasons: string[];
}

export interface ThreadSummary {
  id: string;
  subject: string;
  participants: string;
  /** Adresy nadawców wątku (oddzielone spacjami). */
  senders?: string;
  snippet: string;
  lastDateMs: number;
  unread: boolean;
  starred: boolean;
  count: number;
  risk: Risk;
  dismissed: boolean;
  labels?: string[];
}

export interface ThreadPage {
  threads: ThreadSummary[];
  nextPageToken: string | null;
  /** Prawda, gdy wynik pochodzi z lokalnej pamięci (brak połączenia). */
  offline: boolean;
}

export interface CacheStatus {
  available: boolean;
  enabled: boolean;
  ready: boolean;
  threads: number;
  dbPath: string;
}

export interface Account {
  email: string;
  active: boolean;
}

export interface OutboxItem {
  id: number;
  createdMs: number;
  to: string;
  subject: string;
  /** queued | sending | failed | uncertain */
  state: string;
  error: string | null;
}

export interface FlushResult {
  sent: number;
  failed: number;
}

export interface LabelInfo {
  id: string;
  name: string;
  unread: number;
}

export interface PollResult {
  inboxUnread: number;
  spamUnread: number;
  labels: LabelInfo[];
  notified: number;
  newCount: number;
  spamMoved: number;
  spamFlagged: FlagInfo[];
}

export type SpamMode = "off" | "flag" | "certain" | "aggressive";

export interface SpamConfig {
  mode: SpamMode;
  headers: boolean;
  rules: boolean;
  bayes: boolean;
  lists: boolean;
  provider: string;
  custom: string[];
}

export interface SpamStatus {
  bayesSpam: number;
  bayesHam: number;
  bayesTokens: number;
  bayesReady: boolean;
  listDomains: number;
  listProvider: string | null;
  listAgeHours: number | null;
  providers: { id: string; label: string }[];
}

export interface SpamLogEntry {
  id: string;
  ts: number;
  action: string;
  subject: string;
  sender: string;
  snippet: string;
  reason: string;
  open: boolean;
}

export interface SpamScanOutcome {
  moved: number;
  flagged: number;
  checked: number;
  notes: string[];
}

export interface TrainItem {
  id: string;
  subject: string;
  snippet: string;
  participants: string;
}

export interface FlagInfo {
  id: string;
  reason: string;
}

export interface SyncResult {
  active: boolean;
  changed: string[];
  reset: boolean;
}

export interface Attachment {
  name: string;
  mime: string;
  size: number;
  id?: string | null;
}

export interface SavedFile {
  /** Brak ścieżki oznacza, że skaner wykrył zagrożenie i plik nie został zapisany. */
  path: string | null;
  risky: boolean;
  scan: "clean" | "infected" | "unavailable" | "failed";
  scanDetail: string;
  typeWarning: string | null;
}

export interface SenderLists {
  blocked: string[];
  allowed: string[];
}

export interface MessageView {
  id: string;
  from: string;
  fromEmail: string;
  mine: boolean;
  dateMs: number;
  body: string;
  htmlOnly: boolean;
  html: string;
  attachments: Attachment[];
  to: string;
  cc: string;
  replyTo: string;
  messageId: string;
  references: string;
  risk: Risk;
  /** Weryfikacja nadawcy przez serwer poczty (Gmail: DMARC, WP: DKIM): verified | failed | unknown. */
  auth?: string;
  /** Wypisanie się z listy mailingowej, jeśli nadawca je udostępnia. */
  unsubscribe?: Unsubscribe | null;
}

export interface Unsubscribe {
  url?: string | null;
  mailto?: string | null;
  mailSubject: string;
  mailBody: string;
  oneClick: boolean;
}

export interface MailSource {
  headers: string;
  full: string;
  truncated: boolean;
  size: number;
}

export interface ThreadDetail {
  id: string;
  subject: string;
  messages: MessageView[];
  unread: boolean;
  starred: boolean;
  inInbox: boolean;
  inSpam: boolean;
  inTrash: boolean;
  isDraft: boolean;
  dismissed: boolean;
  offline?: boolean;
  labels?: string[];
}

export interface OutAttachment {
  name: string;
  mime: string;
  dataBase64: string;
}

export interface OutgoingMessage {
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  html: string;
  inReplyTo: string | null;
  references: string | null;
  threadId: string | null;
  draftId: string | null;
  attachments: OutAttachment[];
  /** OpenPGP: podpisz własnym kluczem. */
  pgpSign?: boolean;
  /** OpenPGP: zaszyfruj do kluczy wszystkich odbiorców i własnego. */
  pgpEncrypt?: boolean;
  /** OpenPGP: dołącz własny klucz publiczny. */
  pgpAttachKey?: boolean;
  /** Hasło klucza – tylko na czas tej wysyłki, nigdzie niezapisywane. */
  pgpPassphrase?: string | null;
}

export interface PgpStatus { available: boolean; version: string; error: string | null }

export interface PgpKey {
  fingerprint: string;
  keyId: string;
  uids: string[];
  emails: string[];
  algo: string;
  createdMs: number;
  /** 0 = bez daty ważności. */
  expiresMs: number;
  revoked: boolean;
  expired: boolean;
  canEncrypt: boolean;
  canSign: boolean;
  /** Czy to Twój klucz (z częścią prywatną). */
  secret: boolean;
}

export interface PgpImport { fingerprints: string[]; newKeys: number; unchanged: number; secret: number }

export interface PgpRecipients { available: boolean; missing: string[]; ownKey: boolean }

export interface PgpSig {
  /** good | bad | expired_key | revoked_key | expired_sig | no_key | error */
  status: string;
  fingerprint: string;
  keyId: string;
  signer: string;
  fromMatches: boolean;
  createdMs: number;
}

export interface PgpAtt { name: string; mime: string; size: number; dataBase64: string }

export interface PgpOpened {
  kind: "encrypted" | "signed" | "none";
  decrypted: boolean;
  text: string;
  html: string;
  attachments: PgpAtt[];
  signature: PgpSig | null;
}

export interface SentInfo {
  id: string;
  threadId: string;
}

export interface DraftContent {
  draftId: string;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  html: string;
  inReplyTo: string;
  references: string;
}

export interface SchedItem { id: number; sendAtMs: number; to: string; subject: string }
export interface SnoozeItem { threadId: string; subject: string; wakeMs: number }

export type ThreadAction =
  | "archive" | "unarchive" | "read" | "unread" | "star" | "unstar"
  | "spam" | "notspam" | "trash" | "untrash";

export interface UpdateInfo {
  available: boolean;
  current: string;
  latest: string;
  notes: string;
}

export interface UpdateState {
  appimage: boolean;
  hasPrevious: boolean;
}

// ---------- Poczta IMAP (WP i inne serwery) ----------
export interface ImapAccount { email: string; host: string }
export interface ImapFolder { name: string; label: string; role: string }
export interface ImapRow { uid: number; from: string; subject: string; dateMs: number; unread: boolean; starred: boolean; /** Klucz rozmowy (wiadomości z tym samym kluczem to jeden wątek). */ threadKey?: string }
export interface ImapPage { rows: ImapRow[]; next: number | null; total: number }
export interface ImapStart { folders: ImapFolder[]; folder: string; page: ImapPage; counts: { name: string; unseen: number }[] }
/** Gdzie trafiła wiadomość po przeniesieniu (do cofnięcia). */
export interface ImapActOut { folder?: string | null; uid?: number | null }

export interface ImapMsg {
  uid: number; from: string; to: string; cc: string; subject: string; dateMs: number;
  messageId: string; references: string; replyTo: string;
  text: string; html: string; attachments: Attachment[]; unread: boolean; starred: boolean;
  unsubscribe?: Unsubscribe | null;
  /** Weryfikacja nadawcy przez serwer WP (podpis DKIM domeny z pola „Od”). */
  auth?: string;
  /** Lokalna ocena phishingu (te same reguły co w Gmailu). */
  risk?: Risk;
  /** Klucz do oznaczenia jako bezpiecznej i czy już ją tak oznaczono. */
  safeKey?: string;
  dismissed?: boolean;
}

export interface CalEvent {
  id?: number;
  title: string;
  notes: string;
  startMs: number;
  endMs: number;
  allDay: boolean;
  /** Ile minut przed początkiem przypomnieć; -1 = bez przypomnienia. */
  remindMin: number;
  /** none | daily | weekly | monthly | yearly */
  repeat: string;
  /** Początek ostatniego wystąpienia (ms); 0 = bez końca. */
  untilMs: number;
  reminded?: number;
}
