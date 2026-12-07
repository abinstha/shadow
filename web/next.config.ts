import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  /* config options here */
  cacheComponents: true,
  partialPrefetching: true,
  // @anchor-lang/core's browser bundle requires "fs" in NodeWallet (Node-only, unused here).
  turbopack: {
    resolveAlias: { fs: { browser: "./lib/browser-fs-stub.ts" } },
  },
  // The attack lab moved to "Why it can't be gamed".
  async redirects() {
    return [{ source: "/attack-lab", destination: "/why", permanent: false }];
  },
};

export default nextConfig;
