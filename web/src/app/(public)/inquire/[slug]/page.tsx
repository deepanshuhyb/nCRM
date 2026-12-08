import type { Metadata } from "next";
import { notFound } from "next/navigation";

import { getPublicStudio } from "@/lib/api-server";

import { InquireForm } from "./inquire-form";

export const metadata: Metadata = { title: "Class inquiry" };

export default async function PublicInquiryPage({
  params,
}: {
  params: Promise<{ slug: string }>;
}) {
  const { slug } = await params;
  const studio = await getPublicStudio(slug);
  if (!studio) notFound();
  return (
    <InquireForm
      slug={studio.slug}
      studioName={studio.studio_name}
      branches={studio.branches ?? []}
      styles={studio.styles ?? []}
    />
  );
}
