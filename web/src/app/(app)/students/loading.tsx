import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function Loading() {
  return (
    <LoadingPage>
      <div>
        <span className="skel" style={{ height: 40, width: "min(220px, 55%)" }} />
        <span className="skel mt-3" style={{ height: 18, width: "min(300px, 75%)" }} />
      </div>
      <div className="flex flex-wrap gap-3">
        <span className="skel min-w-[240px] flex-1" style={{ height: 52, borderRadius: 14 }} />
        <span className="skel" style={{ height: 52, width: 260, borderRadius: 14 }} />
      </div>
      <div className="panel p-3 sm:p-5">
        <SkeletonRows rows={8} />
      </div>
    </LoadingPage>
  );
}
