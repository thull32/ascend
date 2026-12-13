// Enrolling in an elective track: the button the roadmap's elective rows use,
// and the same control on the elective's own page.
import { Link, useLocation } from "react-router";
import { useAuth } from "../lib/auth";
import { useRoadmap, useSetElective } from "../lib/queries";
import { Badge, Button, ErrorBox } from "./ui";
import { cn } from "../lib/utils";

export function EnrolButton({ enrolled, busy, onEnrol, className }: { enrolled: boolean; busy: boolean; onEnrol: (enrolled: boolean) => void; className?: string }) {
  return (
    <Button
      variant={enrolled ? "ghost" : "secondary"}
      className={cn("shrink-0 px-2.5 py-1 text-xs", className)}
      disabled={busy}
      aria-busy={busy || undefined}
      onClick={() => onEnrol(!enrolled)}
      data-testid="elective-enrol"
    >
      {enrolled ? "Leave" : "Enrol"}
    </Button>
  );
}

/** The elective note on a track page: who it is for, and enrolment for a signed-in learner. */
export function TrackEnrolment({ track }: { track: string }) {
  const { user } = useAuth();
  const location = useLocation();
  if (!user) {
    return (
      <p className="mb-4 text-sm text-muted" data-testid="elective-note">
        An elective, outside the core path.{" "}
        <Link to="/login" state={{ from: location.pathname }} className="text-accent">
          Sign in
        </Link>{" "}
        to enrol in it and follow it alongside.
      </p>
    );
  }
  return <SignedInEnrolment track={track} />;
}

function SignedInEnrolment({ track }: { track: string }) {
  const roadmap = useRoadmap();
  const setElective = useSetElective();
  const elective = roadmap.data?.electives.find((e) => e.track_slug === track);
  if (roadmap.data && !elective) {
    // Not offered on this learner's roadmap: nothing to enrol in here.
    return (
      <p className="mb-4 text-sm text-muted" data-testid="elective-note">
        An elective, outside the core path.
      </p>
    );
  }
  const enrolled = !!elective?.enrolled;
  const busy = !elective || (setElective.isPending && setElective.variables?.track === track);
  return (
    <div className={cn("mb-4 rounded-xl border border-line bg-elev p-3", enrolled && "border-accent/60")} data-testid="elective-note">
      <div className="flex items-start justify-between gap-3">
        <p className="min-w-0 flex-1 self-center text-sm text-muted">
          {enrolled && <Badge className="mr-2 text-accent">Enrolled</Badge>}
          {enrolled ? (
            <>
              You follow this elective alongside the core path, on your{" "}
              <Link to="/roadmap" className="text-accent">
                roadmap
              </Link>
              . Leave whenever you like, and your progress stays.
            </>
          ) : (
            "An elective, outside the core path. Enrol to follow it alongside; leave whenever you like, and your progress stays."
          )}
        </p>
        <EnrolButton enrolled={enrolled} busy={busy} onEnrol={(enrolled) => setElective.mutate({ track, enrolled })} />
      </div>
      {setElective.error && <ErrorBox error={setElective.error} className="mt-3" />}
    </div>
  );
}
