import { AppHeader } from "@/components/layout/AppHeader";
import { SiteFooter } from "@/components/layout/SiteFooter";

// App shell: every page where you bet, build or check positions.
export default function AppLayout({ children }: { children: React.ReactNode }) {
  return (
    <div className="frame wide">
      <AppHeader />
      <main>{children}</main>
      <SiteFooter />
    </div>
  );
}
