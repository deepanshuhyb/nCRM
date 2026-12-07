import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function Loading() {
  return (
    <LoadingPage>
      <div>
        <span className="skel mb-3" style={{ height: 28, width: 180 }} />
        <span className="skel" style={{ height: 18, width: "min(340px, 80%)" }} />
      </div>
      <div className="panel p-4 sm:p-6">
        <SkeletonRows rows={5} />
      </div>
    </LoadingPage>
  );
}
