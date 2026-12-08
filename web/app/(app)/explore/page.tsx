import type { Metadata } from "next";
import { ExploreView } from "@/components/explore/ExploreView";

export const metadata: Metadata = { title: "Explore · Shadow" };

export default function Explore() {
  return <ExploreView />;
}
