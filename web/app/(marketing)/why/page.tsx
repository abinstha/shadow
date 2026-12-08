import { redirect } from "next/navigation";

// "Why it's fair" now lives on the landing page.
export default function Why() {
  redirect("/#fair");
}
