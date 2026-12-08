import { LandingHeader } from "@/components/layout/LandingHeader";
import { SiteFooter } from "@/components/layout/SiteFooter";

// Landing shell: no wallet, no faucet.
export default function MarketingLayout({ children }: { children: React.ReactNode }) {
  return (
    <div className="frame">
      <LandingHeader />
      <main>{children}</main>
      <SiteFooter />
    </div>
  );
}
