import { Suspense } from "react";
import { ComboView } from "@/components/combo/ComboView";

export default function ComboPage() {
  return (
    <Suspense fallback={null}>
      <ComboView />
    </Suspense>
  );
}
