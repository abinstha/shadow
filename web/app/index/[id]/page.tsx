import { Suspense } from "react";
import { IndexView } from "@/components/IndexView";
import { Loading } from "@/components/Status";

export default function IndexPage() {
  return (
    <Suspense fallback={<Loading what="index" />}>
      <IndexView />
    </Suspense>
  );
}
