import { SkeletonRows } from "@/components/ui";

export default function InquiryLoading() {
  return (
    <div aria-busy="true" aria-label="Loading form" className="panel flex flex-col gap-4 p-6 sm:p-8">
      <span className="skel" style={{ height: 34, width: "min(240px, 65%)" }} />
      <span className="skel" style={{ height: 18, width: "min(340px, 90%)" }} />
      <SkeletonRows rows={4} height={50} />
    </div>
  );
}
