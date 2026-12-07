import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function Loading() {
  return (
    <LoadingPage>
      <div>
        <span className="skel" style={{ height: 40, width: "min(200px, 50%)" }} />
        <span className="skel mt-3" style={{ height: 18, width: "min(360px, 85%)" }} />
      </div>
      <div className="grid grid-cols-1 gap-[18px] lg:grid-cols-3">
        <span className="skel lg:col-span-2" style={{ height: 220, borderRadius: 22 }} />
        <span className="skel" style={{ height: 220, borderRadius: 22 }} />
      </div>
      <div className="grid grid-cols-1 gap-[18px] lg:grid-cols-5">
        <div className="panel p-4 sm:p-6 lg:col-span-3">
          <SkeletonRows rows={6} />
        </div>
        <div className="panel p-4 sm:p-6 lg:col-span-2">
          <SkeletonRows rows={4} />
        </div>
      </div>
    </LoadingPage>
  );
}
