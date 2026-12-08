import { EndCta, Faq, Fair, HowItWorks } from "@/components/home/Sections";
import { Hero } from "@/components/home/Hero";

export default function Home() {
  return (
    <>
      <Hero />
      <HowItWorks />
      <Fair />
      <Faq />
      <EndCta />
    </>
  );
}
