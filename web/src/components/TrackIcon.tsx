import { Activity, Book, Box, Brain, Briefcase, Code2, Compass, Cpu, Database, GitBranch, Layers, Network, Server, Shield, Sparkles, Terminal, Workflow, type LucideProps } from "lucide-react";

const icons: Record<string, React.ComponentType<LucideProps>> = { compass: Compass, layers: Layers, cpu: Cpu, "git-branch": GitBranch, network: Network, database: Database, server: Server, workflow: Workflow, brain: Brain, sparkles: Sparkles, briefcase: Briefcase, book: Book, shield: Shield, activity: Activity, box: Box, code: Code2, terminal: Terminal };

export function TrackIcon({ name, ...props }: { name: string } & LucideProps) {
  const Icon = icons[name] ?? Book;
  return <Icon {...props} />;
}
