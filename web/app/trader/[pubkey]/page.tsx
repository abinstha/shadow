import { Suspense } from "react";
import { TraderView } from "@/components/TraderView";
import { Loading } from "@/components/Status";

export default function TraderPage() {
  return (
    <Suspense fallback={<Loading what="trader" />}>
      <TraderView />
    </Suspense>
  );
}
