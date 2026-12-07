import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function Loading() {
  return (
    <LoadingPage>
      <div>
        <span className="skel" style={{ height: 40, width: "min(280px, 65%)" }} />
        <span className="skel mt-3" style={{ height: 18, width: "min(400px, 85%)" }} />
      </div>
      <div className="panel p-4 sm:p-6">
        <span className="skel mb-4" style={{ height: 320, borderRadius: 18 }} />
        <SkeletonRows rows={2} />
      </div>
    </LoadingPage>
  );
}
