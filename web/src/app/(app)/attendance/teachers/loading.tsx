import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function Loading() {
  return (
    <LoadingPage>
      <div>
        <span className="skel" style={{ height: 40, width: "min(260px, 60%)" }} />
        <span className="skel mt-3" style={{ height: 18, width: "min(360px, 85%)" }} />
      </div>
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <span className="skel" style={{ height: 92, borderRadius: 16 }} />
        <span className="skel" style={{ height: 92, borderRadius: 16 }} />
        <span className="skel" style={{ height: 92, borderRadius: 16 }} />
        <span className="skel" style={{ height: 92, borderRadius: 16 }} />
      </div>
      <div className="panel p-4 sm:p-6">
        <SkeletonRows rows={5} />
      </div>
    </LoadingPage>
  );
}
