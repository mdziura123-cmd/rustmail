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

export interface Risk {
  level: "none" | "warn" | "high";
  score: number;
  reasons: string[];
}

export interface CacheStatus {
  available: boolean;
  enabled: boolean;
  /** Liczba wiadomości zapisanych na tym urządzeniu. */
  mails: number;
  dbPath: string;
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
  /** Weryfikacja nadawcy przez serwer poczty (Google: DMARC, WP: DKIM): verified | failed | unknown. */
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

export interface SchedItem { id: number; sendAtMs: number; to: string; subject: string }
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
export interface ImapRow { uid: number; from: string; subject: string; dateMs: number; unread: boolean; starred: boolean; /** Klucz rozmowy (wiadomości z tym samym kluczem to jeden wątek). */ threadKey?: string; /** Konto – tylko na wspólnej liście. */ acc?: string }
/** `offline`: lista z pamięci tego urządzenia, bo nie ma połączenia. */
export interface ImapPage { rows: ImapRow[]; next: number | null; total: number; offline?: boolean }
export interface ImapStart { folders: ImapFolder[]; folder: string; page: ImapPage; counts: { name: string; unseen: number }[] }
/** Pliki i tekst przekazane z innej aplikacji na telefonie. */
export interface SharedIn { text: string; subject: string; to: string; mailto: string; error: string; files: (OutAttachment & { size: number })[] }

/** Wiadomość w dymku rozmowy. `msg` = null: za duża do podglądu, widać ją po otwarciu. */
export interface TalkItem { folder: string; mine: boolean; uid: number; from: string; date_ms: number; msg: ImapMsg | null }

/** Gdzie trafiły wiadomości po przeniesieniu: pary (stary, nowy numer), do cofnięcia. */
export interface ImapActOut { folder?: string | null; uids: [number, number][] }

export interface ImapMsg {
  uid: number; from: string; to: string; cc: string; subject: string; dateMs: number;
  messageId: string; references: string; replyTo: string;
  text: string; html: string; attachments: Attachment[]; unread: boolean; starred: boolean;
  unsubscribe?: Unsubscribe | null;
  /** Weryfikacja nadawcy przez serwer: verified | failed | unknown; `verifier`: wp | google | pusty. */
  auth?: string;
  verifier?: string;
  /** Kopia z tego urządzenia, bo nie ma połączenia. */
  offline?: boolean;
  /** Lokalna ocena phishingu. */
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

/** Odłożona wiadomość; `id` = „folder|numer”. */
export interface SnoozeItem { id: string; subject: string; wakeMs: number }

export type Security = "tls" | "starttls";

/** Serwery konta: IMAP (odbieranie) i SMTP (wysyłanie). Puste `user` = adres e-mail. */
export interface MailServers {
  host: string;
  port: number;
  sec: Security;
  user: string;
  smtpHost: string;
  smtpPort: number;
  smtpSec: Security;
}

export interface MailPreset { settings: MailServers | null; hint: string | null; blocked: string | null }

/** Informacja po usunięciu logowania przez Google: odłączone konta i niewysłane wiadomości (do kogo, temat). */
export interface GmailNotice { accounts: string[]; waiting: [string, string][] }
