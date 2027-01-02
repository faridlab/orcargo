import { type FormEventHandler, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { Callout } from "@/components/page/Callout";
import { send } from "../api";
import s from "../page.module.css";
import { Button, Copy, Window } from "../parts";
import { Field, Problem, SecretField, useSending } from "./fields";
import { signInProblem } from "./session";
import { useWait } from "./useWait";

type Tested = { sent: true } | { sent: false; reason: string; advice: string };

/** One test message, at most once in 30 seconds; the answer says what to do when it did not arrive. */
export function useTest(path: string) {
  const wait = useWait();
  const [sending, setSending] = useState(false);
  const [result, setResult] = useState<Tested | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const version = useRef(0);
  const clear = () => {
    version.current += 1;
    setProblem(null);
    setResult(null);
  };
  const run = async () => {
    if (sending || wait.left > 0) return;
    setSending(true);
    clear();
    const started = version.current;
    try {
      const answer = await send<Tested>(path, "POST");
      // The settings may have been replaced while the message was on its way.
      if (version.current === started) setResult(answer);
    } catch (error) {
      if (!wait.note(error) && version.current === started) setProblem(signInProblem(error));
    } finally {
      setSending(false);
    }
  };
  // The button is marked as off and stays a button, so the keyboard is still on it when the answer comes.
  return { run, clear, sending, waits: wait.left, off: sending || wait.left > 0, result, problem };
}

interface TestProps {
  test: ReturnType<typeof useTest>;
  success: string;
}

export function TestResult({ test, success }: TestProps) {
  if (test.waits > 0) {
    return (
      <Callout tone="warn" title="Wait before the next test" role="status">
        A test message can be sent once in 30 seconds. Try again in {test.waits}{" "}
        {test.waits === 1 ? "second" : "seconds"}.
      </Callout>
    );
  }
  if (test.problem) {
    return (
      <Callout tone="bad" title="The test was not sent" role="alert">
        {test.problem}
      </Callout>
    );
  }
  if (!test.result) return null;
  return test.result.sent ? (
    <Callout title="The test message was sent" role="status">
      {success}
    </Callout>
  ) : (
    <Callout tone="warn" title="The test message did not arrive" role="alert">
      {test.result.advice}
    </Callout>
  );
}

interface SetupProps {
  replaces: boolean;
  onClose: () => void;
  onSet: () => void;
}

function SaveWindow({
  title,
  onClose,
  save,
  sending,
  children,
}: {
  title: string;
  onClose: () => void;
  save: FormEventHandler<HTMLFormElement>;
  sending: ReturnType<typeof useSending>;
  children: ReactNode;
}) {
  const form = useId();
  return (
    <Window
      title={title}
      onClose={onClose}
      footer={
        <button
          type="submit"
          form={form}
          className={s.button}
          data-tone="main"
          disabled={sending.held}
        >
          {sending.sending ? "Saving…" : "Save"}
        </button>
      }
    >
      <form id={form} className={s.form} autoComplete="off" onSubmit={save}>
        {children}
      </form>
    </Window>
  );
}

function StoredWindow({
  title,
  onClose,
  test,
  success,
  stored,
  children,
}: TestProps & { title: string; onClose: () => void; stored: string; children?: ReactNode }) {
  // The form and its button are gone, so the keyboard goes to the test.
  const next = useRef<HTMLButtonElement>(null);
  useEffect(() => next.current?.focus(), []);
  return (
    <Window
      title={title}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{test.result?.sent ? "Done" : "Test it later"}</Button>
          <Button ref={next} tone="main" aria-disabled={test.off} onClick={test.run}>
            {test.sending
              ? "Sending…"
              : test.result
                ? "Send another test message"
                : "Send a test message"}
          </Button>
        </>
      }
    >
      <div className={s.form}>
        <p>
          {stored} <strong>Nothing was sent yet.</strong> Send a test message now to see that it
          arrives.
        </p>
        <TestResult test={test} success={success} />
        {children}
      </div>
    </Window>
  );
}

const secretInput = {
  autoComplete: "off",
  autoCorrect: "off",
  autoCapitalize: "off",
  "data-1p-ignore": true,
  "data-lpignore": "true",
} as const;

/** A chat number, with an optional minus sign, or the name of a public channel. */
const CHAT = "-?[0-9]{1,20}|@[A-Za-z0-9_]{5,}";

export function ChatWindow({ replaces, onClose, onSet, test, success }: SetupProps & TestProps) {
  const [token, setToken] = useState("");
  const [chat, setChat] = useState("");
  const [saved, setSaved] = useState(false);
  const [emptied, setEmptied] = useState(false);
  const sending = useSending();
  const save = sending.submit(async () => {
    const body = { token: token.trim(), chat: chat.trim() };
    // The token is on its way: nothing of it stays in the page.
    setToken("");
    setEmptied(false);
    try {
      await send("alerts", "POST", body);
    } catch (error) {
      setEmptied(true);
      throw error;
    }
    setSaved(true);
    onSet();
  });
  if (saved) {
    return (
      <StoredWindow
        title="The chat is set"
        onClose={onClose}
        test={test}
        success={success}
        stored="The token and the chat are stored, sealed."
      >
        <p className={s.quiet}>
          Problems that existed before now are not sent to the chat later; only what starts from now
          on.
        </p>
      </StoredWindow>
    );
  }
  return (
    <SaveWindow
      title={replaces ? "Replace the chat of the alerts" : "Set up a Telegram chat"}
      onClose={onClose}
      save={save}
      sending={sending}
    >
      <ChatSteps />
      <SecretField
        label="Bot token"
        hint="As BotFather showed it. Hidden while you type, unless you choose Show. It is sent once, stored sealed, and never shown again."
        value={token}
        onChange={(event) => setToken(event.target.value)}
        name="orcargo-bot-token"
        {...secretInput}
        data-first
        maxLength={256}
        required
      />
      <Field
        label="Chat number"
        hint="Digits, with a minus sign in front for a group, such as -1001234567890. A public channel may be given by its name with @."
        value={chat}
        onChange={(event) => setChat(event.target.value)}
        name="orcargo-chat"
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        pattern={CHAT}
        title="A number, with a minus sign for a group, or @ and the name of a public channel"
        maxLength={64}
        required
      />
      {replaces ? (
        <p className={s.quiet}>
          Saving takes the place of the bot and chat that are set now. Nothing is sent by saving.
        </p>
      ) : (
        <p className={s.quiet}>Nothing is sent by saving. You can send a test message next.</p>
      )}
      <Problem state={sending} />
      {emptied ? (
        <p className={s.quiet} role="status">
          The token field was emptied, as the token is never kept in the page. Paste it again before
          you save once more.
        </p>
      ) : null}
    </SaveWindow>
  );
}

function ChatSteps() {
  return (
    <>
      <p>
        The messages come from a Telegram bot of your own. It takes a few minutes to make one, and
        it costs nothing.
      </p>
      <ol className={s.steps}>
        <li>
          <strong>Make the bot.</strong> In Telegram, open a chat with{" "}
          <a className={s.alertLink} href="https://t.me/BotFather" target="_blank" rel="noreferrer">
            @BotFather
          </a>{" "}
          (the one with the blue tick). Send it <code>/newbot</code> and answer its two questions: a
          name, and a user name that ends in <code>bot</code>. It answers with a long{" "}
          <strong>token</strong> that looks like <code>123456:ABC-DEF…</code>. Whoever has the token
          can write as your bot, so keep it to yourself.
        </li>
        <li>
          <strong>Let the bot write to you.</strong> Open your new bot in Telegram and press Start.
          For a group: add the bot to the group, then write one message in the group.
        </li>
        <li>
          <strong>Find the chat number.</strong> In a private browser window, open{" "}
          <code>https://api.telegram.org/bot&lt;token&gt;/getUpdates</code> with your token in place
          of <code>&lt;token&gt;</code>. In the answer, look for <code>"chat":&#123;"id":</code>:
          the number after it is the chat number. For a group it begins with a minus sign. If the
          answer is empty, write to the bot once more and load the address again.
        </li>
      </ol>
    </>
  );
}

export function AlertWebhookWindow({ replaces, onClose, onSet }: SetupProps) {
  const [url, setUrl] = useState("");
  const [secret, setSecret] = useState<string | null>(null);
  const sending = useSending();
  const next = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (secret !== null) next.current?.focus();
  }, [secret]);
  const save = sending.submit(async () => {
    const made = await send<{ secret: string }>("alerts/webhook", "POST", { url: url.trim() });
    setSecret(made.secret);
    onSet();
  });
  const close = () => {
    setSecret(null);
    onClose();
  };
  if (secret !== null) {
    return (
      <Window
        title="The webhook is set"
        onClose={close}
        footer={
          <Button ref={next} tone="main" onClick={close}>
            I have copied it
          </Button>
        }
      >
        <div className={s.form}>
          <p>
            This secret is shown this once. Your receiver checks every message with it, in the way
            of{" "}
            <a
              className={s.alertLink}
              href="https://www.standardwebhooks.com"
              target="_blank"
              rel="noreferrer"
            >
              Standard Webhooks
            </a>
            .
          </p>
          <Copy label="Secret" value={secret} long />
        </div>
      </Window>
    );
  }
  return (
    <SaveWindow
      title={replaces ? "Replace the webhook" : "Set up a webhook"}
      onClose={close}
      save={save}
      sending={sending}
    >
      <Field
        label="Address"
        type="url"
        required
        placeholder="https://"
        pattern="[Hh][Tt][Tt][Pp][Ss]://.+"
        hint="Use an address that starts with https://."
        value={url}
        onChange={(event) => setUrl(event.target.value)}
        data-first
      />
      {replaces ? <p>Saving makes a new secret. The old one stops working.</p> : null}
      <Problem state={sending} />
    </SaveWindow>
  );
}

const emptyEmail = { server: "", user: "", password: "", from: "", recipients: "" };
type EmailValues = typeof emptyEmail;
type EmailErrors = { user: boolean; password: boolean; to: boolean };

export function EmailWindow({ replaces, onClose, onSet, test, success }: SetupProps & TestProps) {
  const [values, setValues] = useState(emptyEmail);
  const [errors, setErrors] = useState<EmailErrors>({ user: false, password: false, to: false });
  const [saved, setSaved] = useState(false);
  const [emptied, setEmptied] = useState(false);
  const sending = useSending();
  const change = (field: keyof EmailValues, value: string) =>
    setValues((current) => ({ ...current, [field]: value }));
  const save = sending.submit(async () => {
    const { server, user, password, from, recipients } = values;
    const to = recipients
      .split(",")
      .map((address) => address.trim())
      .filter(Boolean);
    const body = { server: server.trim(), user: user.trim(), password, from: from.trim(), to };
    const invalid = {
      user: !body.user && Boolean(password),
      password: Boolean(body.user) && !password,
      to: to.length < 1 || to.length > 5,
    };
    setErrors(invalid);
    if (invalid.user || invalid.password || invalid.to) return;

    // The browser has no use for the password once it has been sent.
    change("password", "");
    setEmptied(false);
    try {
      await send("alerts/email", "POST", body);
    } catch (error) {
      setEmptied(password !== "");
      throw error;
    }
    setSaved(true);
    onSet();
  });
  if (saved) {
    return (
      <StoredWindow
        title="Email is set"
        onClose={onClose}
        test={test}
        success={success}
        stored="The email settings are stored, sealed."
      />
    );
  }
  return (
    <SaveWindow
      title={replaces ? "Replace the email settings" : "Set up email"}
      onClose={onClose}
      save={save}
      sending={sending}
    >
      <EmailFields values={values} errors={errors} onChange={change} />
      <Problem state={sending} />
      {emptied ? (
        <p className={s.quiet} role="status">
          The password field was emptied. Enter the password again before you save once more.
        </p>
      ) : null}
    </SaveWindow>
  );
}

function EmailFields({
  values,
  errors,
  onChange,
}: {
  values: EmailValues;
  errors: EmailErrors;
  onChange: (field: keyof EmailValues, value: string) => void;
}) {
  const loginError = useId();
  const toError = useId();
  const toHint = "Enter one to five addresses, with commas between them.";
  return (
    <>
      <Field
        label="Server"
        hint="smtps:// or smtp://, with the port."
        placeholder="smtps://mail.example.com:465"
        required
        data-first
        value={values.server}
        onChange={(event) => onChange("server", event.target.value)}
      />
      <div className={s.pair}>
        <Field
          label="User"
          value={values.user}
          onChange={(event) => onChange("user", event.target.value)}
          aria-invalid={errors.user || undefined}
          aria-describedby={errors.user ? loginError : undefined}
        />
        <SecretField
          label="Password"
          name="orcargo-email-password"
          {...secretInput}
          value={values.password}
          onChange={(event) => onChange("password", event.target.value)}
          aria-invalid={errors.password || undefined}
          aria-describedby={errors.password ? loginError : undefined}
        />
      </div>
      {errors.user || errors.password ? (
        <p id={loginError} className={s.wrong} role="alert">
          Give both a user and a password, or leave both empty.
        </p>
      ) : null}
      <Field
        label="From"
        inputMode="email"
        required
        value={values.from}
        onChange={(event) => onChange("from", event.target.value)}
      />
      <Field
        label="To"
        inputMode="email"
        placeholder="a@example.com, b@example.com"
        value={values.recipients}
        onChange={(event) => onChange("recipients", event.target.value)}
        aria-invalid={errors.to || undefined}
        {...(errors.to ? { "aria-describedby": toError } : { hint: toHint })}
      />
      {errors.to ? (
        <p id={toError} className={s.wrong} role="alert">
          {toHint}
        </p>
      ) : null}
    </>
  );
}
