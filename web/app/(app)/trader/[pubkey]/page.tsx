import type { Metadata } from "next";
import { Suspense } from "react";
import { TraderView } from "@/components/trader/TraderView";

export const metadata: Metadata = { title: "Trader · Shadow" };

// TraderView reads the [pubkey] param, unknown at prerender: Next 16 needs a Suspense boundary.
export default function TraderPage() {
  return (
    <Suspense fallback={null}>
      <TraderView />
    </Suspense>
  );
}
