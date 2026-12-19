import { Link } from "react-router";
import { PageTitle } from "../components/ui";
import { useFeatures } from "../lib/queries";

// Plain-language description of what the software does with data. Every
// statement here is checked against the code: when the code changes (a new
// third party, a new table, a retention period), change this page with it.
// Retention periods are enforced by crates/core/src/services/retention.rs.
export const PRIVACY_UPDATED = "19 December 2026";

export default function Privacy() {
  const features = useFeatures();
  return (
    <article className="prose-ascend prose mx-auto max-w-3xl" data-testid="privacy">
      <PageTitle title="Privacy" subtitle={`Last updated ${PRIVACY_UPDATED}`} />
      <p>
        Ascend is a free learning platform. This page says what it stores, why, who else sees it, and for how long. The code that does all of
        this is public:{" "}
        <a href="https://github.com/thull32/ascend" target="_blank" rel="noreferrer">
          github.com/thull32/ascend
        </a>
        .
      </p>

      <h2>What we store and why</h2>
      <ul>
        <li>
          <strong>Your account:</strong> email address, display name, optional target company, level and weekly hours, preferred language,
          time zone, daily goal in minutes, the hour for the daily reminder if you turn it on, and the last day a reminder was sent. The password
          is stored only as an Argon2id hash; we never see it.
        </li>
        <li>
          <strong>Your learning:</strong> lessons you complete, the furthest section you have reached in each lesson and when you last
          moved on (so the lesson and today&apos;s plan can pick up where you stopped), the elective tracks you join (a language track, say) and when you joined
          each, quiz answers, code you submit for grading and the result (you can see your
          past attempts under each exercise and problem), activity days (for
          your streak), minutes of active study, the number of review questions you answer each day and which of them were new to you, the number of lesson sections you reach each day (for your daily goal; a minute counts while a lesson,
          problem, review, mock interview or coach page is open and in use, or while an audio episode plays on the listening page, and what you did in it is not recorded), the badges you earn and when, where you are in each audio episode and which you have finished, your daily review schedule (which quiz questions
          are due when, the ones you mark as missed, and how many times you have missed each), when each problem you solved is due to be
          solved again, comments you post, problems you report in lessons and problems (a report on a coding problem includes your latest attempt at it), conversations with
          the AI coach, and mock interview transcripts and grades. If you joined with an invite, which invite it was.
        </li>
        <li>
          <strong>Notifications:</strong> for each device where you turn notifications on, the push subscription your browser gives us: the
          address its push service assigned to that device and the keys to encrypt messages to it, with when you turned it on and when a
          reminder last reached it.
        </li>
        <li>
          <strong>Security records:</strong> sign-in sessions and recognised browsers (only as hashes of random tokens), single-use email
          links (as hashes), and short-lived rate-limit counters keyed by IP address, account or session.
        </li>
        <li>
          <strong>AI usage counters:</strong> how many AI requests and tokens you used each day, to enforce the free daily allowance.
        </li>
        <li>
          <strong>Server logs and metrics:</strong> request paths, status codes, timings and request IDs, used to run and debug the service.
          Metrics and traces are aggregate timings and counts; they do not contain your email, code or messages.
        </li>
      </ul>
      <p>There is no advertising, no analytics or tracking script, and no data is sold.</p>

      <h2>Who at Ascend can see it</h2>
      <p>
        The people who run Ascend have an admin view, used to run the service, moderate discussions and help you when you ask. It shows your
        account details, your progress and the elective tracks you joined, quiz and interview scores, whether your graded attempts passed, your AI usage counts, your sign-in
        sessions, the invite you joined with, and the problem reports you send (with your name and email, so we can follow up). Progress is
        also counted across everyone, to see where learners get stuck; a weekly summary email to admins holds only those totals and lesson
        titles, never your name, email or what you wrote. The code you submit for grading is never listed there: an admin can open one attempt at
        a time, for example to answer your question about it or to check a problem you reported, and every opening is recorded in the audit
        log. It does not show your conversations with the AI coach or your interview transcripts. Admins can sign you out, send you a
        password-reset link (or make one to pass on to you when email cannot reach you), remove a comment or delete an account. Each of those is
        recorded in the same audit log, kept for a year, which holds no email addresses, comment text or code.
      </p>

      <h2>Who else processes it</h2>
      <ul>
        <li>
          <a href="https://railway.com/legal/privacy" target="_blank" rel="noreferrer">
            Railway
          </a>{" "}
          hosts the application and its database in the United States.
        </li>
        <li>
          <a href="https://www.anthropic.com/legal/privacy" target="_blank" rel="noreferrer">
            Anthropic
          </a>{" "}
          receives what an AI feature needs to answer: your message, the lesson or problem, and the code in your editor for the coach; the
          transcript for mock interviews; your goals and progress for roadmap suggestions. Nothing is sent to Anthropic unless you use an AI
          feature.
        </li>
        <li>
          <a href="https://resend.com/legal/privacy-policy" target="_blank" rel="noreferrer">
            Resend
          </a>{" "}
          delivers password-reset and address-confirmation emails, and the daily reminder if you turn it on, so it receives your email address and
          the message.
        </li>
        <li>
          Your browser's push service delivers the daily reminder as a notification if you turn notifications on for a device: Google (
          <a href="https://policies.google.com/privacy" target="_blank" rel="noreferrer">
            privacy policy
          </a>
          ) for Chrome and most other browsers, Mozilla (
          <a href="https://www.mozilla.org/privacy/firefox/" target="_blank" rel="noreferrer">
            privacy notice
          </a>
          ) for Firefox, Apple (
          <a href="https://www.apple.com/legal/privacy/" target="_blank" rel="noreferrer">
            privacy policy
          </a>
          ) for Safari and Microsoft (
          <a href="https://www.microsoft.com/privacy/privacystatement" target="_blank" rel="noreferrer">
            privacy statement
          </a>
          ) for Edge. It receives each message encrypted, so it can see that a message was sent to your device and when, but not what it says.
        </li>
        <li>
          <a href="https://haveibeenpwned.com/Privacy" target="_blank" rel="noreferrer">
            Have I Been Pwned
          </a>{" "}
          is asked whether a new password has appeared in a data breach. Only the first five characters of the password's SHA-1 hash are sent,
          which cannot identify the password or you.
        </li>
        <li>
          <a href="https://www.jsdelivr.com/terms/privacy-policy-jsdelivr-net" target="_blank" rel="noreferrer">
            jsDelivr
          </a>{" "}
          serves the Python runtime your browser downloads the first time you run Python (and PyPI serves any package your code imports), so
          they see your IP address when that happens.
        </li>
      </ul>

      <h2>How long we keep it</h2>
      <ul>
        <li>Code submissions: 180 days, except that your latest attempt and your latest passing attempt at each exercise and problem are kept.</li>
        <li>AI coach conversations: deleted a year after their last message.</li>
        <li>Mock interviews: deleted a year after they took place.</li>
        <li>
          AI usage counters: 90 days. Activity days, and the minutes studied, review questions answered and lesson sections reached each day:
          400 days (streaks look back that far).
        </li>
        <li>
          Daily review episodes and their marks: 30 days. The review schedule itself, with how often you missed each question, and the schedule of
          problems to solve again are kept with your progress.
        </li>
        <li>Admin audit log entries: one year.</li>
        <li>Problem reports: until a year after they are resolved or dismissed. If you delete your account, reports you sent stay, without your name.</li>
        <li>Sessions: signed out after 14 days unused, and after 30 days in any case. Recognised browsers: forgotten after a year unused.</li>
        <li>Email links: expire after one hour (password reset) or seven days (address confirmation), and are deleted when used or expired.</li>
        <li>
          Push subscriptions: until you turn notifications off on that device, its push service reports the subscription gone, or you delete
          your account.
        </li>
        <li>Everything else, such as your profile, progress (including how far you have read in each lesson), quiz answers and badges: until you delete your account.</li>
      </ul>

      <h2>Your choices</h2>
      <p>
        You can change your profile at any time on the <Link to="/profile">profile page</Link>, including turning the daily reminder off and turning
        notifications off on a device, sign out every device there, and delete your account. Deleting it removes your progress, submissions, coach conversations, interviews and sessions immediately. Comments you posted
        stay so that replies keep their context, shown as written by a deleted user.
      </p>

      <h2>Cookies and browser storage</h2>
      <p>
        Two cookies, both required and neither used for tracking: <code>ascend_session</code> keeps you signed in, and <code>ascend_device</code>{" "}
        remembers that this browser has signed in before, so that someone guessing your password cannot lock you out. The browser also stores
        your colour theme and drafts of the code you write, locally, on your device.
      </p>

      <h2>Questions</h2>
      <p>
        {features.data?.contact ? (
          <>
            Email <a href={`mailto:${features.data.contact}`}>{features.data.contact}</a>, or open an issue on{" "}
          </>
        ) : (
          <>Open an issue on </>
        )}
        <a href="https://github.com/thull32/ascend/issues" target="_blank" rel="noreferrer">
          GitHub
        </a>
        . See also the <Link to="/terms">terms of use</Link>.
      </p>
    </article>
  );
}
