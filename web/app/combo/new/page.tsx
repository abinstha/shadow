import { Suspense } from "react";
import { ComboBuilder } from "@/components/ComboBuilder";
import { Loading } from "@/components/Status";

export default function NewComboPage() {
  return (
    <Suspense fallback={<Loading what="combo builder" />}>
      <ComboBuilder />
    </Suspense>
  );
}
