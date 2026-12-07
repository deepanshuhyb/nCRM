import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function Loading() {
  return (
    <LoadingPage>
      <div>
        <span className="skel mb-3" style={{ height: 16, width: 110 }} />
        <span className="skel mt-2" style={{ height: 28, width: 260 }} />
      </div>
      <div className="panel p-4 sm:p-6">
        <SkeletonRows rows={4} />
      </div>
    </LoadingPage>
  );
}
