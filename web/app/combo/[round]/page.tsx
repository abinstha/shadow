import { Suspense } from "react";
import { ComboView } from "@/components/ComboView";
import { Loading } from "@/components/Status";

export default function ComboPage() {
  return (
    <Suspense fallback={<Loading what="combo" />}>
      <ComboView />
    </Suspense>
  );
}
