import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { api, ApiError } from "./api";
import type { User } from "./types";

interface AuthState {
  user: User | null;
  loading: boolean;
  refresh: () => Promise<void>;
  login: (email: string, password: string) => Promise<User>;
  register: (email: string, password: string, display_name: string, invite?: string) => Promise<User>;
  logout: () => Promise<void>;
  update: (patch: Partial<Pick<User, "display_name" | "target_company" | "target_level" | "weekly_hours" | "preferred_language" | "timezone" | "daily_minutes" | "reminder_hour">> & { onboarded?: boolean }) => Promise<User>;
}

/** This device's IANA time zone, if the browser reports a real one. */
export function deviceTimeZone(): string | null {
  try {
    const tz = Intl.DateTimeFormat().resolvedOptions().timeZone;
    return tz && tz !== "Etc/Unknown" ? tz : null;
  } catch {
    return null;
  }
}

/** Accounts made before time zones were stored (or whose browser sent none)
 *  adopt this device's zone once, so streak days are local days. A zone
 *  already set, including one chosen on the profile page, is kept. */
async function adoptDeviceTimeZone(user: User): Promise<User> {
  const tz = deviceTimeZone();
  if (user.timezone || !tz) return user;
  return api.patch<User>("/auth/me", { timezone: tz }).catch(() => user);
}

const AuthContext = createContext<AuthState | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [user, setUser] = useState<User | null>(null);
  const [loading, setLoading] = useState(true);

  const refresh = useCallback(async () => {
    try {
      setUser(await adoptDeviceTimeZone(await api.get<User>("/auth/me")));
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) setUser(null);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const value = useMemo<AuthState>(
    () => ({
      user,
      loading,
      refresh,
      async login(email, password) {
        const u = await adoptDeviceTimeZone(await api.post<User>("/auth/login", { email, password }));
        setUser(u);
        return u;
      },
      async register(email, password, display_name, invite) {
        const u = await api.post<User>("/auth/register", { email, password, display_name, timezone: deviceTimeZone(), invite: invite?.trim() || undefined });
        setUser(u);
        return u;
      },
      async logout() {
        await api.post("/auth/logout");
        setUser(null);
      },
      async update(patch) {
        const u = await api.patch<User>("/auth/me", patch);
        setUser(u);
        return u;
      },
    }),
    [user, loading, refresh],
  );
  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthState {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error("useAuth outside AuthProvider");
  return ctx;
}
