import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function Loading() {
  return (
    <LoadingPage>
      <div>
        <span className="skel" style={{ height: 40, width: "min(180px, 50%)" }} />
        <span className="skel mt-3" style={{ height: 18, width: "min(320px, 80%)" }} />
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
