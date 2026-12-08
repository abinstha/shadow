import type { Metadata } from "next";
import { BuildView } from "@/components/build/BuildView";

export const metadata: Metadata = { title: "Build a combo · Shadow" };

export default function NewComboPage() {
  return <BuildView />;
}
