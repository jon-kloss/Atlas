import React from "react";

type Props = { title: string };

export function Card({ title }: Props) {
  return <div className="card" id="x">{title} é</div>;
}
